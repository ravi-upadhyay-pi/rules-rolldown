// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Generic Bazel/Buck2 workspace resolver plugin for Rolldown (`WorkspacePlugin`).
//!
//! Resolves relative, workspace-rooted (`<workspace_name>/...`), `PackageExports` (`module_name`
//! / `module_name/<subpath>`), CSS bare-relative, and `module_mappings` imports via `oxc_resolve`
//! while enforcing direct deps, `exports` boundaries, multi-root bundle guards, `bundle_data_files`
//! refusal, and duplicate-file conflict checks.

use anyhow::{anyhow, bail, Result};
use arcstr::ArcStr;
use oxc_resolve::{
    is_directory_only_specifier, is_relative_specifier, join_relative_path,
    normalize_workspace_path, resolve_candidate, split_specifier, strip_workspace_prefix,
    ModuleMappings, PackageExports, ResolveMode, ResolveOptions,
};
use rolldown_common::{side_effects::HookSideEffects, ImportKind, ModuleType, ResolvedExternal};
use rolldown_plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

const OXC_MT_QUERY: &str = "?__oxc_mt=";
const HTML_INLINE_PREFIX: &str = "\0html-inline:";
pub const VIRTUAL_EMPTY: &str = "\0oxc:empty";

/// Per-library scoped resolution, module loader, exports boundary, and direct-dep configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopedWorkspaceSpec {
    pub label: String,
    pub package_name: String,
    pub entry: String,
    pub prebundled: bool,
    pub module_name: Option<String>,
    pub exports: BTreeMap<String, String>,
    pub prebundle_dirs: Vec<String>,
    pub prebundle_files: Vec<String>,
    pub srcs: Vec<String>,
    pub assets: Vec<String>,
    pub direct_deps: Option<Vec<String>>,
    pub module_types: BTreeMap<String, String>,
}

/// Direct `rolldown_lib(prebundle = True)` dependency checked for runtime usage.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectPrebundledDep {
    pub label: String,
    #[serde(default)]
    pub entry_short_path: String,
    #[serde(default)]
    pub mjs_short_path: String,
    #[serde(default)]
    pub exported_short_paths: Vec<String>,
    #[serde(default)]
    pub prebundle_dir: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspacePluginConfig {
    pub label: String,
    pub workspace_name: String,
    pub package_name: String,
    pub files: Vec<FileEntry>,
    pub dirs: Vec<FileEntry>,
    pub plugin_tools: BTreeMap<String, FileEntry>,
    pub manifest_path: Option<PathBuf>,
    pub module_mappings: BTreeMap<String, String>,
    pub dts_modules: Vec<String>,
    pub dev_mode: bool,
    pub external_deps: bool,
    pub dir_output: bool,
    pub build_mode: String,
    pub root_libs: Vec<String>,
    pub bundle_assets: Vec<String>,
    pub bundle_data_files: Vec<String>,
    pub plugin_inputs: Vec<String>,
    pub scopes: Vec<ScopedWorkspaceSpec>,
}

pub enum FileOrigin<'a> {
    ExecRoot(&'a Path),
    Runfiles(&'a dyn Fn(&str) -> Result<PathBuf>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub short_path: String,
    pub exec_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runfile_path: Option<String>,
}

impl FileEntry {
    pub fn is_generated(&self) -> bool {
        self.exec_path.starts_with("bazel-out/") || self.exec_path.starts_with("buck-out/")
    }

    pub fn runfile_lookup_path(&self) -> &str {
        self.runfile_path.as_deref().unwrap_or(&self.short_path)
    }
}

#[derive(Debug)]
pub struct WorkspacePlugin {
    resolver: WorkspaceIndex,
    tool_paths: FxHashMap<String, PathBuf>,
    manifest_path: Option<PathBuf>,
    workspace_name: String,
    dev_mode: bool,
    external_deps: bool,
    dir_output: bool,
    build_mode: String,
    resolved_short_paths: Mutex<FxHashSet<String>>,
    reached_root_libs: Mutex<FxHashSet<String>>,
}

impl WorkspacePlugin {
    pub fn new(config: &WorkspacePluginConfig, origin: FileOrigin<'_>) -> Result<Self> {
        let mut tool_paths = FxHashMap::default();
        for (name, entry) in &config.plugin_tools {
            let fs_path = resolve_file_entry_path(entry, &origin)?;
            tool_paths.insert(name.clone(), fs_path);
        }
        let resolver = WorkspaceIndex::build(config, origin)?;
        let build_mode = match config.build_mode.as_str() {
            "bundle" | "lib" | "dev" => config.build_mode.clone(),
            _ if config.dev_mode => "dev".to_string(),
            _ if config.external_deps => "lib".to_string(),
            _ => "bundle".to_string(),
        };
        Ok(Self {
            resolver,
            tool_paths,
            manifest_path: config.manifest_path.clone(),
            workspace_name: config.workspace_name.clone(),
            dev_mode: config.dev_mode,
            external_deps: config.external_deps,
            dir_output: config.dir_output,
            build_mode,
            resolved_short_paths: Mutex::new(FxHashSet::default()),
            reached_root_libs: Mutex::new(FxHashSet::default()),
        })
    }

    pub fn entry_fs_path(&self, entry_short_path: &str) -> Result<PathBuf> {
        let (fs_path, short_path, reached_root) = self
            .resolver
            .entry_fs_path(entry_short_path, self.external_deps)?;
        self.record_resolved_short(&short_path);
        if let Some(root_label) = reached_root {
            self.record_reached_root(root_label);
        }
        Ok(fs_path)
    }

    pub fn short_by_fs_map(&self) -> Arc<FxHashMap<PathBuf, String>> {
        self.resolver.short_by_fs_map()
    }

    fn record_resolved_fs(&self, fs_path: &Path) {
        if let Some(short) = self.resolver.short_by_fs.get(fs_path) {
            self.record_resolved_short(short);
        }
    }

    fn record_resolved_short(&self, short: &str) {
        self.resolved_short_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(short.to_string());
    }

    fn record_reached_root(&self, root_label: String) {
        self.reached_root_libs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(root_label);
    }

    /// Fails fast if any declared root `rolldown_lib` was never reached from bundle entries,
    /// HTML entries, or bundle `assets`.
    pub fn verify_root_libs_reached(&self) -> Result<()> {
        if self.resolver.root_libs.is_empty() || self.external_deps {
            return Ok(());
        }
        let reached = self
            .reached_root_libs
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let unused: Vec<&str> = self
            .resolver
            .root_libs
            .iter()
            .map(String::as_str)
            .filter(|label| !reached.contains(*label))
            .collect();
        if !unused.is_empty() {
            bail!(
                "{}: declared root library(ies) never reached from bundle entries or assets: {} — remove unused root(s) or import from them",
                self.resolver.label,
                unused.join(", ")
            );
        }
        Ok(())
    }

    /// Fails fast if any direct `rolldown_lib(prebundle = True)` dependency was never imported.
    pub fn verify_direct_prebundled_deps(&self, deps: &[DirectPrebundledDep]) -> Result<()> {
        if deps.is_empty() {
            return Ok(());
        }
        let resolved = self
            .resolved_short_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let unused: Vec<String> = deps
            .iter()
            .filter(|d| !is_prebundled_dep_used(d, &resolved))
            .map(|d| {
                let hint = if !d.entry_short_path.is_empty() {
                    format!(" (entry '{}')", d.entry_short_path)
                } else if !d.prebundle_dir.is_empty() {
                    format!(" (dir '{}')", d.prebundle_dir)
                } else {
                    String::new()
                };
                format!("{}{hint}", d.label)
            })
            .collect();
        if !unused.is_empty() {
            bail!(
                "{}: unused pre-bundled dependency(ies) never imported at runtime: {} — remove from `deps` or use `prebundle = False`",
                self.resolver.label,
                unused.join(", ")
            );
        }
        Ok(())
    }
}

fn is_prebundled_dep_used(dep: &DirectPrebundledDep, resolved: &FxHashSet<String>) -> bool {
    if (!dep.mjs_short_path.is_empty() && resolved.contains(&dep.mjs_short_path))
        || (!dep.entry_short_path.is_empty() && resolved.contains(&dep.entry_short_path))
    {
        return true;
    }
    if dep
        .exported_short_paths
        .iter()
        .any(|p| resolved.contains(p))
    {
        return true;
    }
    let dir = dep.prebundle_dir.trim_matches('/');
    if !dir.is_empty() {
        let prefix = format!("{dir}/");
        if resolved.iter().any(|p| p.starts_with(&prefix)) {
            return true;
        }
    }
    false
}

impl Plugin for WorkspacePlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("oxc:workspace")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        match args.specifier {
            "\0oxc:manifest-path" => {
                return Ok(self.manifest_path.as_ref().map(|p| HookResolveIdOutput {
                    id: ArcStr::from(p.to_string_lossy().as_ref()),
                    ..Default::default()
                }));
            }
            "\0oxc:build-mode" => {
                return Ok(Some(HookResolveIdOutput {
                    id: ArcStr::from(self.build_mode.as_str()),
                    ..Default::default()
                }));
            }
            "\0oxc:dev-mode" => {
                return Ok(Some(HookResolveIdOutput {
                    id: ArcStr::from(if self.dev_mode { "true" } else { "false" }),
                    ..Default::default()
                }));
            }
            "\0oxc:external-deps" => {
                return Ok(Some(HookResolveIdOutput {
                    id: ArcStr::from(if self.external_deps { "true" } else { "false" }),
                    ..Default::default()
                }));
            }
            "\0oxc:dir-output" => {
                return Ok(Some(HookResolveIdOutput {
                    id: ArcStr::from(if self.dir_output { "true" } else { "false" }),
                    ..Default::default()
                }));
            }
            "\0oxc:workspace-name" => {
                return Ok(Some(HookResolveIdOutput {
                    id: ArcStr::from(self.workspace_name.as_str()),
                    ..Default::default()
                }));
            }
            other => {
                if let Some(tool_name) = other.strip_prefix("\0oxc:tool:") {
                    return Ok(self.tool_paths.get(tool_name).map(|p| HookResolveIdOutput {
                        id: ArcStr::from(p.to_string_lossy().as_ref()),
                        ..Default::default()
                    }));
                }
                if let Some(fs_query) = other.strip_prefix("\0oxc:short-path:") {
                    return Ok(self.resolver.importer_short_path(Some(fs_query)).map(|sp| {
                        HookResolveIdOutput {
                            id: ArcStr::from(sp),
                            ..Default::default()
                        }
                    }));
                }
            }
        }
        let mode = resolve_mode_for(args.importer, args.kind);
        if self.external_deps {
            let out = self.resolver.try_resolve_with_externals_mode(
                args.specifier,
                args.importer,
                mode,
            )?;
            if let Some(ref resolved) = out {
                let clean = split_specifier(resolved.id.as_str()).path;
                self.record_resolved_fs(Path::new(clean));
            }
            return Ok(out);
        }
        let Some((id, reached_root)) =
            self.resolver
                .try_resolve_full(args.specifier, args.importer, mode, args.is_entry)?
        else {
            return Ok(None);
        };
        if let Some(root_label) = reached_root {
            self.record_reached_root(root_label);
        }
        let clean = split_specifier(id.as_str()).path;
        self.record_resolved_fs(Path::new(clean));
        Ok(Some(HookResolveIdOutput {
            id,
            ..Default::default()
        }))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if args.id == VIRTUAL_EMPTY {
            return Ok(Some(HookLoadOutput {
                code: ArcStr::from("export {};\n"),
                module_type: Some(ModuleType::Js),
                ..Default::default()
            }));
        }
        if let Some((fs_path, mt_name)) = args.id.split_once(OXC_MT_QUERY) {
            return Ok(Some(load_file_with_module_type(
                Path::new(fs_path),
                mt_name,
            )?));
        }
        if !args.id.contains('?') {
            if let Some(mt_name) = self.resolver.owned_scope_module_type(Path::new(args.id)) {
                return Ok(Some(load_file_with_module_type(
                    Path::new(args.id),
                    mt_name,
                )?));
            }
        }
        Ok(None)
    }
}

#[derive(Debug)]
struct CompiledScope {
    label: String,
    exports: Option<PackageExports>,
    prebundle_exported_paths: FxHashSet<String>,
    direct_deps: Option<FxHashSet<String>>,
    sorted_module_types: Vec<(String, String)>,
}

#[derive(Debug)]
struct WorkspaceIndex {
    label: String,
    workspace_name: String,
    dev_mode: bool,
    fs_by_short: FxHashMap<String, PathBuf>,
    short_by_fs: Arc<FxHashMap<PathBuf, String>>,
    module_mappings: ModuleMappings,
    dts_modules: FxHashSet<String>,
    root_libs: Vec<String>,
    root_lib_scope_indices: FxHashSet<usize>,
    bundle_assets: FxHashSet<String>,
    bundle_data_files: FxHashSet<String>,
    plugin_inputs: FxHashSet<String>,
    scopes: Vec<CompiledScope>,
    export_module_scopes: Vec<usize>,
    owned_scope_by_short: FxHashMap<String, usize>,
}

impl WorkspaceIndex {
    fn build(config: &WorkspacePluginConfig, origin: FileOrigin<'_>) -> Result<Self> {
        let mut fs_by_short = FxHashMap::default();
        let mut short_by_fs = FxHashMap::default();
        for f in &config.files {
            register_file_entry(f, &origin, &mut fs_by_short, &mut short_by_fs)?;
        }
        for d in &config.dirs {
            register_dir_entry(d, &origin, &mut fs_by_short, &mut short_by_fs)?;
        }
        let workspace_name = config.workspace_name.trim_matches('/').to_string();
        let module_mappings = ModuleMappings::new(&config.module_mappings);
        let mut scopes: Vec<CompiledScope> = Vec::new();
        let mut owned_scope_by_short = FxHashMap::default();
        let mut module_name_owner: FxHashMap<String, usize> = FxHashMap::default();
        let mut root_lib_scope_indices = FxHashSet::default();
        let root_lib_set: FxHashSet<&str> = config.root_libs.iter().map(String::as_str).collect();
        for s in &config.scopes {
            let idx = scopes.len();
            if root_lib_set.contains(s.label.as_str()) {
                root_lib_scope_indices.insert(idx);
            }
            for src in &s.srcs {
                owned_scope_by_short.insert(norm_short(src), idx);
            }
            for asset in &s.assets {
                owned_scope_by_short.entry(norm_short(asset)).or_insert(idx);
            }
            for pb in &s.prebundle_files {
                owned_scope_by_short.insert(norm_short(pb), idx);
            }
            for pb_dir in &s.prebundle_dirs {
                let prefix = format!("{}/", pb_dir.trim_matches('/'));
                if prefix != "/" {
                    for short in fs_by_short.keys() {
                        if short.starts_with(&prefix) {
                            owned_scope_by_short.insert(short.clone(), idx);
                        }
                    }
                }
            }
            let exports = compile_scope_exports(s, &config.label)?;
            let mut prebundle_exported_paths = FxHashSet::default();
            if let Some(ref exp) = exports {
                for exported_path in exp.exported_paths() {
                    owned_scope_by_short
                        .entry(exported_path.clone())
                        .or_insert(idx);
                    if let Some(fs_path) = fs_by_short.get(exported_path) {
                        let mapped = short_by_fs.get(fs_path).or_else(|| {
                            fs::canonicalize(fs_path)
                                .ok()
                                .and_then(|c| short_by_fs.get(&c))
                        });
                        if let Some(mapped_short) = mapped {
                            if mapped_short != exported_path
                                && owned_scope_by_short.get(mapped_short).copied() == Some(idx)
                            {
                                prebundle_exported_paths.insert(mapped_short.clone());
                            }
                        }
                    }
                }
                if let Some(mod_name) = exp.module_name() {
                    if let Some(&prev_idx) = module_name_owner.get(mod_name) {
                        if scopes[prev_idx].label != s.label {
                            bail!(
                                "{}: conflicting module_name '{}' claimed by both '{}' and '{}'",
                                config.label,
                                mod_name,
                                scopes[prev_idx].label,
                                s.label
                            );
                        }
                    } else {
                        module_name_owner.insert(mod_name.to_string(), idx);
                    }
                }
            }
            let mut sorted_module_types: Vec<(String, String)> = s
                .module_types
                .iter()
                .map(|(ext, ty)| {
                    let norm_ext = if ext.starts_with('.') {
                        ext.clone()
                    } else {
                        format!(".{ext}")
                    };
                    (norm_ext, ty.clone())
                })
                .collect();
            for (_, ty) in &sorted_module_types {
                parse_module_type(ty)?;
            }
            sorted_module_types
                .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
            let direct_deps = s
                .direct_deps
                .as_ref()
                .map(|deps| deps.iter().cloned().collect::<FxHashSet<String>>());
            scopes.push(CompiledScope {
                label: s.label.clone(),
                exports,
                prebundle_exported_paths,
                direct_deps,
                sorted_module_types,
            });
        }
        let mut export_module_scopes: Vec<usize> = scopes
            .iter()
            .enumerate()
            .filter_map(|(idx, s)| {
                s.exports
                    .as_ref()
                    .and_then(|e| e.module_name())
                    .map(|_| idx)
            })
            .collect();
        export_module_scopes.sort_by(|&a, &b| {
            let ma = scopes[a]
                .exports
                .as_ref()
                .and_then(|e| e.module_name())
                .unwrap_or("");
            let mb = scopes[b]
                .exports
                .as_ref()
                .and_then(|e| e.module_name())
                .unwrap_or("");
            mb.len().cmp(&ma.len()).then_with(|| ma.cmp(mb))
        });
        Ok(Self {
            label: config.label.clone(),
            workspace_name,
            dev_mode: config.dev_mode,
            fs_by_short,
            short_by_fs: Arc::new(short_by_fs),
            module_mappings,
            dts_modules: config.dts_modules.iter().cloned().collect(),
            root_libs: config.root_libs.clone(),
            root_lib_scope_indices,
            bundle_assets: config.bundle_assets.iter().map(|p| norm_short(p)).collect(),
            bundle_data_files: config
                .bundle_data_files
                .iter()
                .map(|p| norm_short(p))
                .collect(),
            plugin_inputs: config.plugin_inputs.iter().map(|p| norm_short(p)).collect(),
            scopes,
            export_module_scopes,
            owned_scope_by_short,
        })
    }

    fn resolve_options(&self) -> ResolveOptions {
        ResolveOptions {
            reject_sibling_ambiguity: true,
            workspace_prefix: self.workspace_name.clone(),
        }
    }

    fn owned_scope_module_type(&self, fs_path: &Path) -> Option<&str> {
        let short = self.short_by_fs.get(fs_path)?;
        let &idx = self.owned_scope_by_short.get(short)?;
        match_module_type(short, &self.scopes[idx].sorted_module_types)
    }

    fn effective_scoped_module_type(
        &self,
        target_short: &str,
        importer: Option<&str>,
    ) -> Option<&str> {
        if let Some(&owner_idx) = self.owned_scope_by_short.get(target_short) {
            if let Some(mt) =
                match_module_type(target_short, &self.scopes[owner_idx].sorted_module_types)
            {
                return Some(mt);
            }
        }
        let imp_idx = self.importer_scope_idx(importer)?;
        match_module_type(target_short, &self.scopes[imp_idx].sorted_module_types)
    }

    fn importer_scope_idx(&self, importer: Option<&str>) -> Option<usize> {
        let imp_short = self.importer_short_path(importer)?;
        self.owned_scope_by_short.get(imp_short).copied()
    }

    fn maybe_tag_scoped_module_type(&self, resolved: ArcStr, importer: Option<&str>) -> ArcStr {
        if resolved.contains('?') {
            return resolved;
        }
        let Some(imp_idx) = self.importer_scope_idx(importer) else {
            return resolved;
        };
        let imp_scope = &self.scopes[imp_idx];
        if imp_scope.sorted_module_types.is_empty() {
            return resolved;
        }
        let Some(target_short) = self.short_by_fs.get(Path::new(resolved.as_str())) else {
            return resolved;
        };
        if self.owned_scope_by_short.get(target_short).copied() == Some(imp_idx) {
            return resolved;
        }
        if let Some(&owner_idx) = self.owned_scope_by_short.get(target_short) {
            if match_module_type(target_short, &self.scopes[owner_idx].sorted_module_types)
                .is_some()
            {
                return resolved;
            }
        }
        if let Some(mt) = match_module_type(target_short, &imp_scope.sorted_module_types) {
            return ArcStr::from(format!("{resolved}{OXC_MT_QUERY}{mt}"));
        }
        resolved
    }

    fn format_workspace_id(&self, subpath: &str) -> String {
        if self.workspace_name.is_empty() {
            subpath.to_string()
        } else {
            format!("{}/{subpath}", self.workspace_name)
        }
    }

    fn entry_fs_path(
        &self,
        entry_short_path: &str,
        external_deps: bool,
    ) -> Result<(PathBuf, String, Option<String>)> {
        let norm = norm_short(entry_short_path);
        let opts = self.resolve_options();
        let resolved_short = resolve_candidate(
            &self.fs_by_short,
            &norm,
            false,
            ResolveMode::JsTs,
            &opts,
            entry_short_path,
        )
        .map_err(|e| anyhow!("{}: {e}", self.label))?
        .ok_or_else(|| {
            anyhow!(
                "{}: entry '{}' not found in Rolldown module graph (available files: {})",
                self.label,
                entry_short_path,
                self.fs_by_short.len()
            )
        })?;
        let reached_root = if external_deps {
            None
        } else {
            self.enforce_access_guards(&resolved_short, entry_short_path, None, true, false)?
        };
        let fs_path = self
            .fs_by_short
            .get(&resolved_short)
            .cloned()
            .ok_or_else(|| {
                anyhow!(
                    "{}: entry '{}' missing filesystem mapping",
                    self.label,
                    resolved_short
                )
            })?;
        Ok((fs_path, resolved_short, reached_root))
    }

    fn short_by_fs_map(&self) -> Arc<FxHashMap<PathBuf, String>> {
        Arc::clone(&self.short_by_fs)
    }

    fn try_resolve_with_externals_mode(
        &self,
        spec: &str,
        importer: Option<&str>,
        mode: ResolveMode,
    ) -> Result<Option<HookResolveIdOutput>> {
        if spec.starts_with('\0') {
            return Ok((spec == VIRTUAL_EMPTY).then(|| HookResolveIdOutput {
                id: ArcStr::from(spec),
                ..Default::default()
            }));
        }
        let split = split_specifier(spec);
        let opts = self.resolve_options();
        let with_suffix = |base: String| -> ArcStr {
            if split.suffix().is_empty() {
                ArcStr::from(base)
            } else {
                ArcStr::from(format!("{base}{}", split.suffix()))
            }
        };
        if Path::new(split.path).is_absolute()
            && self.short_by_fs.contains_key(Path::new(split.path))
        {
            return Ok(Some(HookResolveIdOutput {
                id: ArcStr::from(split.path),
                ..Default::default()
            }));
        }
        if is_relative_specifier(split.path) {
            let Some(imp_short) = self.importer_short_path(importer) else {
                return Ok(None);
            };
            let joined = join_relative_path(imp_short, split.path, spec)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(split.path);
            return self.resolve_or_externalize_candidate(
                &joined,
                dir_only,
                mode,
                &opts,
                spec,
                importer,
                with_suffix(self.format_workspace_id(&joined)),
            );
        }
        if let Some(rest) = strip_workspace_prefix(split.path, &opts.workspace_prefix) {
            let imp_short = self.importer_short_path(importer);
            let norm = normalize_workspace_path(rest, spec, imp_short)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(rest);
            return self.resolve_or_externalize_candidate(
                &norm,
                dir_only,
                mode,
                &opts,
                spec,
                importer,
                ArcStr::from(spec),
            );
        }
        if mode == ResolveMode::CssOrHtml && !split.path.starts_with('/') {
            if let Some(imp_short) = self.importer_short_path(importer) {
                let joined = join_relative_path(imp_short, split.path, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?;
                let dir_only = is_directory_only_specifier(split.path);
                if let Some(resolved_short) =
                    resolve_candidate(&self.fs_by_short, &joined, dir_only, mode, &opts, spec)
                        .map_err(|e| anyhow!("{}: {e}", self.label))?
                {
                    return self.finalize_external_deps_hit(
                        &resolved_short,
                        importer,
                        with_suffix(self.format_workspace_id(&resolved_short)),
                    );
                }
            }
        }
        for &scope_idx in &self.export_module_scopes {
            let exp = self.scopes[scope_idx].exports.as_ref().unwrap();
            if let Some(target_short) = exp
                .resolve_module_specifier(split.path, spec)
                .map_err(|e| anyhow!("{}: {e}", self.label))?
            {
                if let Some(resolved_short) =
                    resolve_candidate(&self.fs_by_short, target_short, false, mode, &opts, spec)
                        .map_err(|e| anyhow!("{}: {e}", self.label))?
                {
                    return self.finalize_external_deps_hit(
                        &resolved_short,
                        importer,
                        ArcStr::from(spec),
                    );
                }
                return Ok(Some(HookResolveIdOutput {
                    id: ArcStr::from(spec),
                    external: Some(ResolvedExternal::Bool(true)),
                    side_effects: target_short
                        .ends_with(".css")
                        .then_some(HookSideEffects::True),
                    ..Default::default()
                }));
            }
        }
        if let Some(mapped) = self.module_mappings.candidates_for(split.path).next() {
            let imp_short = self.importer_short_path(importer);
            let norm = normalize_workspace_path(&mapped, spec, imp_short)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(&mapped);
            if let Some(resolved_short) =
                resolve_candidate(&self.fs_by_short, &norm, dir_only, mode, &opts, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?
            {
                return self.finalize_external_deps_hit(
                    &resolved_short,
                    importer,
                    with_suffix(self.format_workspace_id(&resolved_short)),
                );
            }
            return Ok(Some(HookResolveIdOutput {
                id: with_suffix(self.format_workspace_id(&norm)),
                external: Some(ResolvedExternal::Bool(true)),
                side_effects: norm.ends_with(".css").then_some(HookSideEffects::True),
                ..Default::default()
            }));
        }
        if self.dts_modules.contains(split.path) {
            return Ok(Some(HookResolveIdOutput {
                id: ArcStr::from(VIRTUAL_EMPTY),
                ..Default::default()
            }));
        }
        Ok(Some(HookResolveIdOutput {
            id: ArcStr::from(spec),
            external: Some(ResolvedExternal::Bool(true)),
            side_effects: split
                .path
                .ends_with(".css")
                .then_some(HookSideEffects::True),
            ..Default::default()
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_or_externalize_candidate(
        &self,
        candidate: &str,
        dir_only: bool,
        mode: ResolveMode,
        opts: &ResolveOptions,
        raw_spec: &str,
        importer: Option<&str>,
        external_id: ArcStr,
    ) -> Result<Option<HookResolveIdOutput>> {
        if let Some(resolved_short) =
            resolve_candidate(&self.fs_by_short, candidate, dir_only, mode, opts, raw_spec)
                .map_err(|e| anyhow!("{}: {e}", self.label))?
        {
            return self.finalize_external_deps_hit(&resolved_short, importer, external_id);
        }
        Ok(Some(HookResolveIdOutput {
            id: external_id,
            external: Some(ResolvedExternal::Bool(true)),
            side_effects: is_css_path(candidate).then_some(HookSideEffects::True),
            ..Default::default()
        }))
    }

    fn finalize_external_deps_hit(
        &self,
        resolved_short: &str,
        importer: Option<&str>,
        external_id: ArcStr,
    ) -> Result<Option<HookResolveIdOutput>> {
        if is_css_path(resolved_short) {
            let non_css_override = self
                .effective_scoped_module_type(resolved_short, importer)
                .is_some_and(|mt| mt != "css");
            if !non_css_override {
                return Ok(Some(HookResolveIdOutput {
                    id: external_id,
                    external: Some(ResolvedExternal::Bool(true)),
                    side_effects: Some(HookSideEffects::True),
                    ..Default::default()
                }));
            }
        }
        let fs_path = self.fs_by_short.get(resolved_short).ok_or_else(|| {
            anyhow!(
                "{}: missing filesystem path for '{resolved_short}'",
                self.label
            )
        })?;
        let id = self.maybe_tag_scoped_module_type(
            ArcStr::from(fs_path.to_string_lossy().as_ref()),
            importer,
        );
        Ok(Some(HookResolveIdOutput {
            id,
            ..Default::default()
        }))
    }

    fn enforce_access_guards(
        &self,
        target_short: &str,
        raw_spec: &str,
        importer: Option<&str>,
        is_entry: bool,
        is_html_static_lookup: bool,
    ) -> Result<Option<String>> {
        let imp_short = self.importer_short_path(importer);
        if !is_html_static_lookup && self.bundle_data_files.contains(target_short) {
            bail!(
                "{}: cannot import '{}' — file is declared in `data` (opaque static passthrough) and cannot be imported as a module",
                self.label,
                target_short
            );
        }
        let target_scope = self.owned_scope_by_short.get(target_short).copied();
        let imp_scope = if importer.is_some_and(|i| i.starts_with(HTML_INLINE_PREFIX)) {
            None
        } else {
            imp_short.and_then(|s| self.owned_scope_by_short.get(s).copied())
        };
        if let Some(target_idx) = target_scope {
            let scope = &self.scopes[target_idx];
            if let Some(exp) = &scope.exports {
                let same_scope = imp_scope == Some(target_idx);
                if !same_scope && !scope.prebundle_exported_paths.contains(target_short) {
                    exp.check_direct_path(target_short, raw_spec)
                        .map_err(|e| anyhow!("{}: {e}", self.label))?;
                }
            }
        }
        if let (Some(imp_idx), Some(target_idx)) = (imp_scope, target_scope) {
            if imp_idx != target_idx {
                if let Some(ref allowed_deps) = self.scopes[imp_idx].direct_deps {
                    let target_label = &self.scopes[target_idx].label;
                    if !allowed_deps.contains(target_label) {
                        bail!(
                            "{}: '{}' (in {}) cannot import '{}' (owned by {}): missing direct dependency on {}",
                            self.label,
                            imp_short.unwrap_or("<unknown>"),
                            self.scopes[imp_idx].label,
                            target_short,
                            target_label,
                            target_label
                        );
                    }
                }
            }
        }
        let mut reached_root = None;
        if !self.root_libs.is_empty() && !is_html_static_lookup {
            let is_virtual_non_html =
                importer.is_some_and(|i| i.starts_with('\0') && !i.starts_with(HTML_INLINE_PREFIX));
            let is_bundle_owned_importer = imp_scope.is_none()
                && imp_short.is_some_and(|s| {
                    self.bundle_assets.contains(s)
                        || self.plugin_inputs.contains(s)
                        || is_html_path(s)
                });
            let is_bundle_root = !is_virtual_non_html
                && (importer.is_none()
                    || is_entry
                    || importer.is_some_and(|i| i.starts_with(HTML_INLINE_PREFIX))
                    || is_bundle_owned_importer);
            if is_bundle_root {
                let is_bundle_owned = self.bundle_assets.contains(target_short)
                    || self.plugin_inputs.contains(target_short);
                let in_root_lib =
                    target_scope.filter(|idx| self.root_lib_scope_indices.contains(idx));
                if let Some(root_idx) = in_root_lib {
                    reached_root = Some(self.scopes[root_idx].label.clone());
                } else if !is_bundle_owned {
                    let from_desc = importer.unwrap_or("<bundle-entry>");
                    bail!(
                        "{}: bundle root '{}' cannot import '{}' — bundle entries and assets may only import public files of declared root libraries ([{}]), bundle `assets`, or `plugin_inputs`",
                        self.label,
                        from_desc,
                        target_short,
                        self.root_libs.join(", ")
                    );
                }
            }
        }
        Ok(reached_root)
    }

    fn try_resolve_full(
        &self,
        spec: &str,
        importer: Option<&str>,
        mode: ResolveMode,
        is_entry: bool,
    ) -> Result<Option<(ArcStr, Option<String>)>> {
        if spec.starts_with('\0') {
            return Ok((spec == VIRTUAL_EMPTY).then(|| (ArcStr::from(spec), None)));
        }
        let split = split_specifier(spec);
        let opts = self.resolve_options();
        let imp_short = self.importer_short_path(importer);
        let html_static = is_html_static_lookup(importer, is_entry);
        if Path::new(split.path).is_absolute() {
            if let Some(resolved_short) = self.short_by_fs.get(Path::new(split.path)) {
                if self.dev_mode && importer.is_none() && !is_entry {
                    if !html_static && self.bundle_data_files.contains(resolved_short) {
                        bail!(
                            "{}: cannot import '{}' — file is declared in `data` (opaque static passthrough) and cannot be imported as a module",
                            self.label,
                            resolved_short
                        );
                    }
                    return Ok(Some((ArcStr::from(split.path), None)));
                }
                let reached = self.enforce_access_guards(
                    resolved_short,
                    spec,
                    importer,
                    is_entry,
                    html_static,
                )?;
                return Ok(Some((
                    self.maybe_tag_scoped_module_type(ArcStr::from(split.path), importer),
                    reached,
                )));
            }
        }
        if is_relative_specifier(split.path) {
            let Some(imp_sp) = imp_short else {
                return Ok(None);
            };
            let joined = join_relative_path(imp_sp, split.path, spec)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(split.path);
            let resolved_short =
                resolve_candidate(&self.fs_by_short, &joined, dir_only, mode, &opts, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?
                    .ok_or_else(|| {
                        anyhow!(
                    "{}: cannot resolve relative import '{}' from '{}' in workspace srcs or deps",
                    self.label,
                    spec,
                    imp_sp
                )
                    })?;
            return self.finalize_resolved_hit(
                &resolved_short,
                spec,
                importer,
                is_entry,
                html_static,
            );
        }
        if let Some(rest) = strip_workspace_prefix(split.path, &opts.workspace_prefix) {
            let norm = normalize_workspace_path(rest, spec, imp_short)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(rest);
            let resolved_short =
                resolve_candidate(&self.fs_by_short, &norm, dir_only, mode, &opts, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?
                    .ok_or_else(|| {
                        anyhow!(
                            "{}: cannot resolve '{}' in workspace srcs or deps",
                            self.label,
                            spec
                        )
                    })?;
            return self.finalize_resolved_hit(
                &resolved_short,
                spec,
                importer,
                is_entry,
                html_static,
            );
        }
        if mode == ResolveMode::CssOrHtml && !split.path.starts_with('/') {
            if let Some(imp_sp) = imp_short {
                let joined = join_relative_path(imp_sp, split.path, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?;
                let dir_only = is_directory_only_specifier(split.path);
                if let Some(resolved_short) =
                    resolve_candidate(&self.fs_by_short, &joined, dir_only, mode, &opts, spec)
                        .map_err(|e| anyhow!("{}: {e}", self.label))?
                {
                    return self.finalize_resolved_hit(
                        &resolved_short,
                        spec,
                        importer,
                        is_entry,
                        html_static,
                    );
                }
            }
        }
        for &scope_idx in &self.export_module_scopes {
            let exp = self.scopes[scope_idx].exports.as_ref().unwrap();
            if let Some(target_short) = exp
                .resolve_module_specifier(split.path, spec)
                .map_err(|e| anyhow!("{}: {e}", self.label))?
            {
                let resolved_short =
                    resolve_candidate(&self.fs_by_short, target_short, false, mode, &opts, spec)
                        .map_err(|e| anyhow!("{}: {e}", self.label))?
                        .ok_or_else(|| {
                            anyhow!(
                        "{}: exported path '{}' for '{}' not found in workspace srcs or deps",
                        self.label,
                        target_short,
                        spec
                    )
                        })?;
                return self.finalize_resolved_hit(
                    &resolved_short,
                    spec,
                    importer,
                    is_entry,
                    html_static,
                );
            }
        }
        for mapped in self.module_mappings.candidates_for(split.path) {
            let norm = normalize_workspace_path(&mapped, spec, imp_short)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(&mapped);
            if let Some(resolved_short) =
                resolve_candidate(&self.fs_by_short, &norm, dir_only, mode, &opts, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?
            {
                return self.finalize_resolved_hit(
                    &resolved_short,
                    spec,
                    importer,
                    is_entry,
                    html_static,
                );
            }
        }
        if self.workspace_name.is_empty() && !split.path.starts_with('/') {
            let norm = normalize_workspace_path(split.path, spec, imp_short)
                .map_err(|e| anyhow!("{}: {e}", self.label))?;
            let dir_only = is_directory_only_specifier(split.path);
            if let Some(resolved_short) =
                resolve_candidate(&self.fs_by_short, &norm, dir_only, mode, &opts, spec)
                    .map_err(|e| anyhow!("{}: {e}", self.label))?
            {
                return self.finalize_resolved_hit(
                    &resolved_short,
                    spec,
                    importer,
                    is_entry,
                    html_static,
                );
            }
        }
        if self.dts_modules.contains(split.path) {
            return Ok(Some((ArcStr::from(VIRTUAL_EMPTY), None)));
        }
        Ok(None)
    }

    fn finalize_resolved_hit(
        &self,
        resolved_short: &str,
        raw_spec: &str,
        importer: Option<&str>,
        is_entry: bool,
        html_static: bool,
    ) -> Result<Option<(ArcStr, Option<String>)>> {
        let reached =
            self.enforce_access_guards(resolved_short, raw_spec, importer, is_entry, html_static)?;
        let fs_path = self.fs_by_short.get(resolved_short).ok_or_else(|| {
            anyhow!(
                "{}: missing filesystem mapping for '{resolved_short}'",
                self.label
            )
        })?;
        let id = self.maybe_tag_scoped_module_type(
            ArcStr::from(fs_path.to_string_lossy().as_ref()),
            importer,
        );
        Ok(Some((id, reached)))
    }

    fn importer_short_path<'a>(&'a self, importer: Option<&'a str>) -> Option<&'a str> {
        let imp = importer?;
        if let Some(html_short) = parse_html_inline_short_path(imp) {
            return Some(html_short);
        }
        let clean = split_specifier(imp).path;
        self.short_by_fs.get(Path::new(clean)).map(String::as_str)
    }
}

fn compile_scope_exports(
    s: &ScopedWorkspaceSpec,
    owner_label: &str,
) -> Result<Option<PackageExports>> {
    if !s.exports.is_empty() {
        return Ok(Some(
            PackageExports::new(s.label.clone(), s.module_name.clone(), s.exports.clone())
                .map_err(|e| anyhow!("{owner_label}: {e}"))?,
        ));
    }
    if s.prebundled && !s.entry.is_empty() {
        let fallback = BTreeMap::from([(".".to_string(), s.entry.clone())]);
        return Ok(Some(
            PackageExports::new(s.label.clone(), s.module_name.clone(), fallback)
                .map_err(|e| anyhow!("{owner_label}: {e}"))?,
        ));
    }
    Ok(None)
}

fn norm_short(path: &str) -> String {
    path.trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

fn parse_html_inline_short_path(importer: &str) -> Option<&str> {
    let rest = importer.strip_prefix(HTML_INLINE_PREFIX)?;
    let path = rest.split_once('#').map_or(rest, |(p, _)| p);
    let trimmed = path.trim_start_matches("./").trim_start_matches('/');
    (!trimmed.is_empty()).then_some(trimmed)
}

fn is_css_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("css"))
}

fn is_html_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

fn resolve_mode_for(importer: Option<&str>, kind: ImportKind) -> ResolveMode {
    if matches!(kind, ImportKind::AtImport | ImportKind::UrlImport) {
        return ResolveMode::CssOrHtml;
    }
    let Some(imp) = importer else {
        return ResolveMode::JsTs;
    };
    if imp.starts_with(HTML_INLINE_PREFIX) {
        return ResolveMode::JsTs;
    }
    let path = split_specifier(imp).path;
    if is_css_path(path) || is_html_path(path) {
        ResolveMode::CssOrHtml
    } else {
        ResolveMode::JsTs
    }
}

fn is_html_static_lookup(importer: Option<&str>, is_entry: bool) -> bool {
    if is_entry {
        return false;
    }
    let Some(imp) = importer else {
        return false;
    };
    if imp.starts_with('\0') {
        return false;
    }
    is_html_path(split_specifier(imp).path)
}

fn resolve_file_entry_path(entry: &FileEntry, origin: &FileOrigin<'_>) -> Result<PathBuf> {
    match origin {
        FileOrigin::ExecRoot(cwd) => Ok(cwd.join(&entry.exec_path)),
        FileOrigin::Runfiles(resolve) => make_abs_normalized(resolve(entry.runfile_lookup_path())?),
    }
}

pub fn register_file_entry(
    entry: &FileEntry,
    origin: &FileOrigin<'_>,
    fs_by_short: &mut FxHashMap<String, PathBuf>,
    short_by_fs: &mut FxHashMap<PathBuf, String>,
) -> Result<()> {
    let short_key = norm_short(&entry.short_path);
    let fs_path = match origin {
        FileOrigin::ExecRoot(cwd) => {
            let p = cwd.join(&entry.exec_path);
            if let Ok(canon) = fs::canonicalize(&p) {
                short_by_fs.insert(canon, short_key.clone());
            }
            p
        }
        FileOrigin::Runfiles(resolve) => {
            let rf_path = make_abs_normalized(resolve(entry.runfile_lookup_path())?)?;
            let resolved = if entry.is_generated() {
                rf_path.clone()
            } else {
                fs::canonicalize(&rf_path)
                    .ok()
                    .filter(|canon| {
                        rf_path.extension().is_some() && canon.extension() == rf_path.extension()
                    })
                    .unwrap_or_else(|| rf_path.clone())
            };
            if resolved != rf_path {
                short_by_fs.insert(rf_path, short_key.clone());
            }
            resolved
        }
    };
    if let Some(existing) = fs_by_short.get(&short_key) {
        if !same_physical_file(existing, &fs_path) {
            bail!(
                "conflicting physical files mapped to canonical short path '{}': '{}' vs '{}'",
                short_key,
                existing.display(),
                fs_path.display()
            );
        }
        return Ok(());
    }
    short_by_fs.insert(fs_path.clone(), short_key.clone());
    fs_by_short.insert(short_key, fs_path);
    Ok(())
}

fn same_physical_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn register_dir_entry(
    entry: &FileEntry,
    origin: &FileOrigin<'_>,
    fs_by_short: &mut FxHashMap<String, PathBuf>,
    short_by_fs: &mut FxHashMap<PathBuf, String>,
) -> Result<()> {
    let dir_path = match origin {
        FileOrigin::ExecRoot(cwd) => cwd.join(&entry.exec_path),
        FileOrigin::Runfiles(resolve) => make_abs_normalized(resolve(&entry.short_path)?)?,
    };
    if !dir_path.is_dir() {
        return Ok(());
    }
    let mut stack = vec![(dir_path, norm_short(&entry.short_path))];
    while let Some((cur_dir, cur_short)) = stack.pop() {
        for item in fs::read_dir(&cur_dir)? {
            let item = item?;
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let short = if cur_short.is_empty() {
                name
            } else {
                format!("{cur_short}/{name}")
            };
            if path.is_dir() {
                stack.push((path, short));
            } else if !short.ends_with(".map") {
                if let Ok(canon) = fs::canonicalize(&path) {
                    short_by_fs.insert(canon, short.clone());
                }
                short_by_fs.insert(path.clone(), short.clone());
                fs_by_short.insert(short, path);
            }
        }
    }
    Ok(())
}

fn make_abs_normalized(path: PathBuf) -> Result<PathBuf> {
    let abs = if path.is_absolute() {
        path
    } else {
        env::current_dir()?.join(path)
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            Component::Normal(c) => out.push(c),
        }
    }
    Ok(out)
}

fn match_module_type<'a>(path: &str, sorted: &'a [(String, String)]) -> Option<&'a str> {
    sorted
        .iter()
        .find_map(|(ext, ty)| path.ends_with(ext.as_str()).then_some(ty.as_str()))
}

pub fn parse_module_type(raw: &str) -> Result<ModuleType> {
    match raw {
        "js" => Ok(ModuleType::Js),
        "jsx" => Ok(ModuleType::Jsx),
        "ts" => Ok(ModuleType::Ts),
        "tsx" => Ok(ModuleType::Tsx),
        "json" => Ok(ModuleType::Json),
        "text" => Ok(ModuleType::Text),
        "base64" => Ok(ModuleType::Base64),
        "dataurl" => Ok(ModuleType::Dataurl),
        "binary" => Ok(ModuleType::Binary),
        "empty" => Ok(ModuleType::Empty),
        "css" => Ok(ModuleType::Css),
        other => bail!(
            "unsupported module_type '{other}' (expected one of: js, jsx, ts, tsx, json, text, base64, dataurl, binary, empty, css)"
        ),
    }
}

fn load_file_with_module_type(path: &Path, mt_name: &str) -> Result<HookLoadOutput> {
    let mt = parse_module_type(mt_name)?;
    match mt {
        ModuleType::Empty => Ok(HookLoadOutput {
            code: ArcStr::from("export {};\n"),
            module_type: Some(ModuleType::Js),
            ..Default::default()
        }),
        ModuleType::Text => {
            let text = fs::read_to_string(path)?;
            let encoded = serde_json::to_string(&text)?;
            Ok(HookLoadOutput {
                code: ArcStr::from(format!("export default {encoded};\n")),
                module_type: Some(ModuleType::Js),
                ..Default::default()
            })
        }
        ModuleType::Base64 => {
            let bytes = fs::read(path)?;
            let b64 = encode_base64(&bytes);
            Ok(HookLoadOutput {
                code: ArcStr::from(format!("export default \"{b64}\";\n")),
                module_type: Some(ModuleType::Js),
                ..Default::default()
            })
        }
        ModuleType::Dataurl => {
            let bytes = fs::read(path)?;
            let mime = mime_type_for_path(path);
            let b64 = encode_base64(&bytes);
            Ok(HookLoadOutput {
                code: ArcStr::from(format!("export default \"data:{mime};base64,{b64}\";\n")),
                module_type: Some(ModuleType::Js),
                ..Default::default()
            })
        }
        _ => {
            let content = fs::read_to_string(path)?;
            Ok(HookLoadOutput {
                code: ArcStr::from(content),
                module_type: Some(mt),
                ..Default::default()
            })
        }
    }
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "css" => "text/css",
        "json" => "application/json",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
