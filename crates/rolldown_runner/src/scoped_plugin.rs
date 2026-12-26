use anyhow::{bail, Result};
use arcstr::ArcStr;
use rolldown_common::{
    ModuleInfo, NormalModule, Output, ResolvedExternal, RollupRenderedChunk, WatcherChangeKind,
};
use rolldown_plugin::{
    HookAddonArgs, HookAugmentChunkHashReturn, HookBuildEndArgs, HookBuildStartArgs,
    HookCloseBundleArgs, HookGenerateBundleArgs, HookHotUpdateArgs, HookHotUpdateReturn,
    HookInjectionOutputReturn, HookLoadArgs, HookLoadReturn, HookNoopReturn, HookRenderChunkArgs,
    HookRenderChunkReturn, HookRenderErrorArgs, HookRenderStartArgs, HookResolveFileUrlArgs,
    HookResolveFileUrlReturn, HookResolveIdArgs, HookResolveIdReturn, HookTransformArgs,
    HookTransformAstArgs, HookTransformAstReturn, HookTransformReturn, HookUsage,
    HookWriteBundleArgs, Plugin, PluginContext, PluginHookMeta, SharedLoadPluginContext,
    SharedTransformPluginContext,
};
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

const PLUGIN_TAG_PARAM: &str = "__oxc_p=";

/// Explicit allowlist scope for a library-level plugin instance.
#[derive(Debug, Clone, Default)]
pub struct PluginScope {
    pub label: String,
    pub allowed_short_paths: FxHashSet<String>,
    /// Extra watched paths (e.g. `plugin_inputs`) forwarded to `watch_change` and `hot_update`.
    pub watched_short_paths: FxHashSet<String>,
}

/// Explicit exclusion scope for a bundle-level plugin instance.
#[derive(Debug, Clone, Default)]
pub struct BundleScope {
    pub label: String,
    /// Library-owned short paths (`srcs`, `assets`, `prebundle_files`, `exports`, and files under
    /// `prebundle_dirs`) that bundle plugins must never load or transform.
    pub excluded_lib_short_paths: FxHashSet<String>,
}

/// Scoping mode enforced by [`ScopedPlugin`].
#[derive(Debug, Clone)]
pub enum PluginScopeMode {
    /// Library-scoped plugin restricted to its own `srcs`, `assets`, and owned virtual IDs.
    LibraryAllowlist(PluginScope),
    /// Bundle-scoped plugin permitted on bundle hooks, virtual modules, and bundle assets,
    /// while excluded from loading or transforming any library-owned files.
    BundleExcludeLibs(BundleScope),
}

impl PluginScopeMode {
    pub fn label(&self) -> &str {
        match self {
            Self::LibraryAllowlist(scope) => &scope.label,
            Self::BundleExcludeLibs(bundle) => &bundle.label,
        }
    }
}

/// Tracks whether an active user-declared plugin matched any files or bundle outputs.
#[derive(Debug)]
pub struct PluginUsageTracker {
    pub plugin_id: &'static str,
    pub scope_label: String,
    pub observable: bool,
    hits: AtomicUsize,
}

impl PluginUsageTracker {
    pub fn new(plugin_id: &'static str, scope_label: String, observable: bool) -> Self {
        Self {
            plugin_id,
            scope_label,
            observable,
            hits: AtomicUsize::new(0),
        }
    }

    pub fn record_hit(&self) {
        self.hits.fetch_add(1, Ordering::Relaxed);
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }
}

/// Verifies that every observable user-declared plugin matched at least one file/asset.
pub fn verify_plugin_usage(trackers: &[Arc<PluginUsageTracker>]) -> Result<()> {
    let unused: Vec<String> = trackers
        .iter()
        .filter(|t| t.observable && t.hits() == 0)
        .map(|t| format!("'{}' on {}", t.plugin_id, t.scope_label))
        .collect();
    if !unused.is_empty() {
        bail!(
            "unused plugin(s) matched 0 files/assets: {} — remove them from `plugins` or verify your target config",
            unused.join(", ")
        );
    }
    Ok(())
}

/// Computes a deterministic 16-hex tag from `(plugin_id, canonical_options_json)`.
pub fn compute_plugin_tag(plugin_id: &str, options: &Value) -> String {
    let canonical = canonicalize_json(options);
    let json = serde_json::to_string(&canonical).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in plugin_id
        .as_bytes()
        .iter()
        .chain(b"\0")
        .chain(json.as_bytes())
    {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn canonicalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in sorted {
                out.insert(k.clone(), canonicalize_json(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

fn is_virtual_or_query_id(id: &str) -> bool {
    id.starts_with('\0') || id.contains('?')
}

pub(crate) fn tag_plugin_id(id: &str, tag: &str) -> String {
    if extract_plugin_tag(id).is_some() {
        return id.to_string();
    }
    if id.contains('?') {
        format!("{id}&{PLUGIN_TAG_PARAM}{tag}")
    } else {
        format!("{id}?{PLUGIN_TAG_PARAM}{tag}")
    }
}

pub(crate) fn extract_plugin_tag(id: &str) -> Option<(&str, String)> {
    let (base, query) = id.split_once('?')?;
    let mut found_tag = None;
    let mut remaining = Vec::new();
    for seg in query.split('&') {
        if found_tag.is_none() {
            if let Some(tag) = seg.strip_prefix(PLUGIN_TAG_PARAM) {
                if !tag.is_empty() {
                    found_tag = Some(tag);
                    continue;
                }
            }
        }
        remaining.push(seg);
    }
    let tag = found_tag?;
    let stripped = if remaining.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", remaining.join("&"))
    };
    Some((tag, stripped))
}

pub(crate) fn norm_short_path(path: &str) -> String {
    path.trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

pub(crate) fn lookup_by_short_path<'a, V>(
    id: &str,
    short_by_fs: &FxHashMap<PathBuf, String>,
    table: &'a FxHashMap<String, V>,
) -> Option<&'a V> {
    let clean = id.split_once('?').map_or(id, |(s, _)| s);
    if let Some(short) = short_by_fs.get(Path::new(clean)) {
        return table.get(short);
    }
    let norm = norm_short_path(clean);
    if let Some(v) = table.get(&norm) {
        return Some(v);
    }
    Path::new(clean).is_absolute().then(|| {
        clean
            .match_indices('/')
            .find_map(|(i, _)| table.get(&clean[i + 1..]))
    })?
}

pub(crate) fn id_in_short_path_set(
    id: &str,
    short_by_fs: &FxHashMap<PathBuf, String>,
    allowed: &FxHashSet<String>,
) -> bool {
    if allowed.is_empty() {
        return false;
    }
    let clean = id.split_once('?').map_or(id, |(s, _)| s);
    if let Some(short) = short_by_fs.get(Path::new(clean)) {
        return allowed.contains(short);
    }
    let norm = norm_short_path(clean);
    if allowed.contains(&norm) {
        return true;
    }
    Path::new(clean).is_absolute()
        && clean
            .match_indices('/')
            .any(|(i, _)| allowed.contains(&clean[i + 1..]))
}

fn has_observable_hooks(usage: HookUsage) -> bool {
    usage.intersects(
        HookUsage::ResolveId
            | HookUsage::Load
            | HookUsage::Transform
            | HookUsage::RenderChunk
            | HookUsage::GenerateBundle
            | HookUsage::Banner
            | HookUsage::Footer
            | HookUsage::Intro
            | HookUsage::Outro
            | HookUsage::AugmentChunkHash
            | HookUsage::ResolveFileUrl,
    )
}

fn bundle_fingerprint(bundle: &[Output]) -> Vec<(String, usize, u64)> {
    bundle
        .iter()
        .map(|item| {
            let bytes = item.content_as_bytes();
            let mut hasher = FxHasher::default();
            bytes.hash(&mut hasher);
            (item.filename().to_string(), bytes.len(), hasher.finish())
        })
        .collect()
}

/// Static-dispatch wrapper enforcing library allowlist isolation, bundle library-exclusion,
/// `?__oxc_p=<tag>` auto-namespacing, scoped `hot_update`, and fail-fast usage tracking for any
/// `rolldown_plugin::Plugin`.
#[derive(Debug)]
pub struct ScopedPlugin<P> {
    inner: P,
    scope: PluginScopeMode,
    plugin_tag: String,
    short_by_fs: Arc<FxHashMap<PathBuf, String>>,
    owned_virtual_ids: RwLock<FxHashSet<String>>,
    tracker: Option<Arc<PluginUsageTracker>>,
}

impl<P: Plugin> ScopedPlugin<P> {
    pub fn new(
        plugin_id: &'static str,
        inner: P,
        scope: PluginScopeMode,
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
        track_usage: bool,
    ) -> (Self, Option<Arc<PluginUsageTracker>>) {
        Self::new_with_options(
            plugin_id,
            &Value::Null,
            inner,
            scope,
            short_by_fs,
            track_usage,
        )
    }

    pub fn new_with_options(
        plugin_id: &'static str,
        options: &Value,
        inner: P,
        scope: PluginScopeMode,
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
        track_usage: bool,
    ) -> (Self, Option<Arc<PluginUsageTracker>>) {
        let observable = has_observable_hooks(inner.register_hook_usage());
        let tracker = track_usage.then(|| {
            Arc::new(PluginUsageTracker::new(
                plugin_id,
                scope.label().to_string(),
                observable,
            ))
        });
        let plugin_tag = compute_plugin_tag(plugin_id, options);
        let wrapped = Self {
            inner,
            scope,
            plugin_tag,
            short_by_fs,
            owned_virtual_ids: RwLock::new(FxHashSet::default()),
            tracker: tracker.clone(),
        };
        (wrapped, tracker)
    }

    pub fn plugin_tag(&self) -> &str {
        &self.plugin_tag
    }

    fn record_hit(&self) {
        if let Some(t) = &self.tracker {
            t.record_hit();
        }
    }

    fn resolve_for_inner<'a>(&self, id: &'a str) -> Option<Cow<'a, str>> {
        match &self.scope {
            PluginScopeMode::LibraryAllowlist(scope) => {
                if let Some((tag, stripped)) = extract_plugin_tag(id) {
                    return (tag == self.plugin_tag).then_some(Cow::Owned(stripped));
                }
                id_in_short_path_set(id, &self.short_by_fs, &scope.allowed_short_paths)
                    .then_some(Cow::Borrowed(id))
            }
            PluginScopeMode::BundleExcludeLibs(bundle) => {
                if extract_plugin_tag(id).is_some() {
                    return None;
                }
                if id.starts_with('\0') {
                    return Some(Cow::Borrowed(id));
                }
                (!id_in_short_path_set(id, &self.short_by_fs, &bundle.excluded_lib_short_paths))
                    .then_some(Cow::Borrowed(id))
            }
        }
    }

    fn is_watched_path(&self, path: &str) -> bool {
        match &self.scope {
            PluginScopeMode::LibraryAllowlist(scope) => {
                self.resolve_for_inner(path).is_some()
                    || id_in_short_path_set(path, &self.short_by_fs, &scope.watched_short_paths)
            }
            PluginScopeMode::BundleExcludeLibs(_) => self.resolve_for_inner(path).is_some(),
        }
    }

    fn partition_hot_update_modules(
        &self,
        args: &HookHotUpdateArgs,
    ) -> Option<(HookHotUpdateArgs, Vec<ArcStr>)> {
        let mut in_scope_modules = Vec::new();
        let mut out_of_scope_modules = Vec::new();
        for module_id in &args.modules {
            if let Some(stripped) = self.resolve_for_inner(module_id.as_str()) {
                in_scope_modules.push(ArcStr::from(stripped.as_ref()));
            } else {
                out_of_scope_modules.push(module_id.clone());
            }
        }
        if !self.is_watched_path(args.file.as_str()) && in_scope_modules.is_empty() {
            return None;
        }
        Some((
            HookHotUpdateArgs {
                kind: args.kind,
                file: args.file.clone(),
                modules: in_scope_modules,
            },
            out_of_scope_modules,
        ))
    }

    fn merge_hot_update_modules(
        &self,
        scope: &PluginScope,
        out_of_scope_modules: Vec<ArcStr>,
        inner_returned: Vec<ArcStr>,
    ) -> Vec<ArcStr> {
        let mut merged = out_of_scope_modules;
        let owned_virtual = self
            .owned_virtual_ids
            .read()
            .unwrap_or_else(|e| e.into_inner());
        for id in inner_returned {
            let final_id = if extract_plugin_tag(id.as_str()).is_some() {
                id
            } else if is_virtual_or_query_id(id.as_str())
                || owned_virtual.contains(id.as_str())
                || !id_in_short_path_set(id.as_str(), &self.short_by_fs, &scope.allowed_short_paths)
            {
                ArcStr::from(tag_plugin_id(id.as_str(), &self.plugin_tag))
            } else {
                id
            };
            if !merged
                .iter()
                .any(|existing| existing.as_str() == final_id.as_str())
            {
                merged.push(final_id);
            }
        }
        merged
    }
}

macro_rules! forward_hook {
    ($fn_name:ident, $meta_name:ident, ($($arg:ident : $ty:ty),*), $ret:ty) => {
        async fn $fn_name(&self, ctx: &PluginContext, $($arg: $ty),*) -> $ret {
            self.inner.$fn_name(ctx, $($arg),*).await
        }
        fn $meta_name(&self) -> Option<PluginHookMeta> {
            self.inner.$meta_name()
        }
    };
}

macro_rules! forward_tracked_option_hook {
    ($fn_name:ident, $meta_name:ident, ($($arg:ident : $ty:ty),*), $ret:ty) => {
        async fn $fn_name(&self, ctx: &PluginContext, $($arg: $ty),*) -> $ret {
            let out = self.inner.$fn_name(ctx, $($arg),*).await?;
            if out.is_some() {
                self.record_hit();
            }
            Ok(out)
        }
        fn $meta_name(&self) -> Option<PluginHookMeta> {
            self.inner.$meta_name()
        }
    };
}

impl<P: Plugin> Plugin for ScopedPlugin<P> {
    fn name(&self) -> Cow<'static, str> {
        self.inner.name()
    }

    fn register_hook_usage(&self) -> HookUsage {
        self.inner.register_hook_usage()
    }

    forward_hook!(
        build_start,
        build_start_meta,
        (args: &HookBuildStartArgs<'_>),
        HookNoopReturn
    );
    forward_hook!(
        build_end,
        build_end_meta,
        (args: Option<&HookBuildEndArgs<'_>>),
        HookNoopReturn
    );
    forward_hook!(
        render_start,
        render_start_meta,
        (args: &HookRenderStartArgs<'_>),
        HookNoopReturn
    );
    forward_hook!(
        render_error,
        render_error_meta,
        (args: &HookRenderErrorArgs<'_>),
        HookNoopReturn
    );
    forward_hook!(
        write_bundle,
        write_bundle_meta,
        (args: &mut HookWriteBundleArgs<'_>),
        HookNoopReturn
    );
    forward_hook!(
        close_bundle,
        close_bundle_meta,
        (args: Option<&HookCloseBundleArgs<'_>>),
        HookNoopReturn
    );
    forward_hook!(close_watcher, close_watcher_meta, (), HookNoopReturn);

    forward_tracked_option_hook!(
        banner,
        banner_meta,
        (args: &HookAddonArgs),
        HookInjectionOutputReturn
    );
    forward_tracked_option_hook!(
        footer,
        footer_meta,
        (args: &HookAddonArgs),
        HookInjectionOutputReturn
    );
    forward_tracked_option_hook!(
        intro,
        intro_meta,
        (args: &HookAddonArgs),
        HookInjectionOutputReturn
    );
    forward_tracked_option_hook!(
        outro,
        outro_meta,
        (args: &HookAddonArgs),
        HookInjectionOutputReturn
    );
    forward_tracked_option_hook!(
        render_chunk,
        render_chunk_meta,
        (args: &HookRenderChunkArgs<'_>),
        HookRenderChunkReturn
    );
    forward_tracked_option_hook!(
        augment_chunk_hash,
        augment_chunk_hash_meta,
        (chunk: Arc<RollupRenderedChunk>),
        HookAugmentChunkHashReturn
    );
    forward_tracked_option_hook!(
        resolve_file_url,
        resolve_file_url_meta,
        (args: &HookResolveFileUrlArgs<'_>),
        HookResolveFileUrlReturn
    );

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let PluginScopeMode::LibraryAllowlist(scope) = &self.scope else {
            if extract_plugin_tag(args.specifier).is_some()
                || args
                    .importer
                    .is_some_and(|imp| extract_plugin_tag(imp).is_some())
            {
                return Ok(None);
            }
            let out = self.inner.resolve_id(ctx, args).await?;
            if out.is_some() {
                self.record_hit();
            }
            return Ok(out);
        };
        let Some(imp) = args.importer else {
            return Ok(None);
        };
        let Some(stripped_imp) = self.resolve_for_inner(imp) else {
            return Ok(None);
        };
        let stripped_spec = match extract_plugin_tag(args.specifier) {
            Some((tag, stripped)) if tag == self.plugin_tag => Cow::Owned(stripped),
            Some(_) => return Ok(None),
            None => Cow::Borrowed(args.specifier),
        };
        let forwarded = HookResolveIdArgs {
            importer: Some(stripped_imp.as_ref()),
            specifier: stripped_spec.as_ref(),
            is_entry: args.is_entry,
            kind: args.kind,
            custom: Arc::clone(&args.custom),
        };
        let mut out = self.inner.resolve_id(ctx, &forwarded).await?;
        if let Some(ref mut resolved) = out {
            self.record_hit();
            let is_external = !matches!(
                resolved.external,
                None | Some(ResolvedExternal::Bool(false))
            );
            if !is_external
                && (is_virtual_or_query_id(resolved.id.as_str())
                    || !id_in_short_path_set(
                        resolved.id.as_str(),
                        &self.short_by_fs,
                        &scope.allowed_short_paths,
                    ))
            {
                let raw_id = resolved.id.to_string();
                self.owned_virtual_ids
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(raw_id.clone());
                resolved.id = ArcStr::from(tag_plugin_id(&raw_id, &self.plugin_tag));
            }
        }
        Ok(out)
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        self.inner.resolve_id_meta()
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let Some(stripped_id) = self.resolve_for_inner(args.id) else {
            return Ok(None);
        };
        let forwarded = HookLoadArgs {
            id: stripped_id.as_ref(),
            ..*args
        };
        let out = self.inner.load(ctx, &forwarded).await?;
        if out.is_some() {
            self.record_hit();
        }
        Ok(out)
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        self.inner.load_meta()
    }

    async fn transform(
        &self,
        ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        let Some(stripped_id) = self.resolve_for_inner(args.id) else {
            return Ok(None);
        };
        let forwarded = HookTransformArgs {
            id: stripped_id.as_ref(),
            ..*args
        };
        let out = self.inner.transform(ctx, &forwarded).await?;
        if out.is_some() {
            self.record_hit();
        }
        Ok(out)
    }

    fn transform_meta(&self) -> Option<PluginHookMeta> {
        self.inner.transform_meta()
    }

    async fn transform_ast(
        &self,
        ctx: &PluginContext,
        args: HookTransformAstArgs<'_>,
    ) -> HookTransformAstReturn {
        let Some(stripped_id) = self.resolve_for_inner(args.id) else {
            return Ok(args.ast);
        };
        let forwarded = HookTransformAstArgs {
            id: stripped_id.as_ref(),
            ..args
        };
        self.inner.transform_ast(ctx, forwarded).await
    }

    fn transform_ast_meta(&self) -> Option<PluginHookMeta> {
        self.inner.transform_ast_meta()
    }

    async fn module_parsed(
        &self,
        ctx: &PluginContext,
        module_info: Arc<ModuleInfo>,
        normal_module: &NormalModule,
    ) -> HookNoopReturn {
        if self.resolve_for_inner(module_info.id.as_str()).is_none() {
            return Ok(());
        }
        self.inner
            .module_parsed(ctx, module_info, normal_module)
            .await
    }

    fn module_parsed_meta(&self) -> Option<PluginHookMeta> {
        self.inner.module_parsed_meta()
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let before = self
            .tracker
            .as_ref()
            .map(|_| bundle_fingerprint(args.bundle));
        self.inner.generate_bundle(ctx, args).await?;
        if let Some(before_fp) = before {
            if bundle_fingerprint(args.bundle) != before_fp {
                self.record_hit();
            }
        }
        Ok(())
    }

    fn generate_bundle_meta(&self) -> Option<PluginHookMeta> {
        self.inner.generate_bundle_meta()
    }

    async fn watch_change(
        &self,
        ctx: &PluginContext,
        path: &str,
        event: WatcherChangeKind,
    ) -> HookNoopReturn {
        if !self.is_watched_path(path) {
            return Ok(());
        }
        self.inner.watch_change(ctx, path, event).await
    }

    fn watch_change_meta(&self) -> Option<PluginHookMeta> {
        self.inner.watch_change_meta()
    }

    async fn hot_update(
        &self,
        ctx: &PluginContext,
        args: &HookHotUpdateArgs,
    ) -> HookHotUpdateReturn {
        let PluginScopeMode::LibraryAllowlist(scope) = &self.scope else {
            return self.inner.hot_update(ctx, args).await;
        };
        let Some((inner_args, out_of_scope_modules)) = self.partition_hot_update_modules(args)
        else {
            return Ok(None);
        };
        let Some(inner_returned) = self.inner.hot_update(ctx, &inner_args).await? else {
            return Ok(None);
        };
        Ok(Some(self.merge_hot_update_modules(
            scope,
            out_of_scope_modules,
            inner_returned,
        )))
    }

    fn hot_update_meta(&self) -> Option<PluginHookMeta> {
        self.inner.hot_update_meta()
    }
}
