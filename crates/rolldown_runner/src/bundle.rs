//! Real Rolldown bundling engine supporting multi-entry/multi-chunk library prebundling
//! (`--build-mode lib`) and single-file or directory application bundling (`--build-mode bundle`).

use crate::define_plugin::{BundleDefineEntry, ScopeDefineEntry, ScopedDefinePlugin};
use crate::manifest::{prebundle_entry_stem, OxcManifest, ScopeSpec};
use crate::registry::PluginRegistry;
use crate::scope_jsx_plugin::{ScopeJsxEntry, ScopeJsxPlugin};
use crate::scoped_plugin::{
    norm_short_path, verify_plugin_usage, BundleScope, PluginScope, PluginUsageTracker,
};
use crate::workspace_plugin::{FileOrigin, WorkspacePlugin};
use anyhow::{anyhow, bail, Result};
use clap::Args;
use rolldown::{
    BundleOutput, Bundler, BundlerOptions, BundlerTransformOptions, CodeSplittingMode, Either,
    InputItem, JsxOptions, OutputFormat, Platform, RawMinifyOptions, SourceMapPathTransform,
    SourceMapType, TsConfig,
};
use rolldown_common::Output;
use rolldown_error::{BuildDiagnostic, Diagnostic, DiagnosticOptions, EventKind};
use rolldown_plugin::Pluginable;
use rustc_hash::{FxHashMap, FxHashSet};
use std::env;
use std::fs;
use std::iter::once;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[derive(Args, Debug, Clone, Default)]
pub struct BundleSettings {
    #[arg(long, default_value = "")]
    pub format: String,
    #[arg(long)]
    pub minify: bool,
    #[arg(long)]
    pub chunks: bool,
    #[arg(long)]
    pub dir_output: bool,
    #[arg(long)]
    pub copy_static_files: bool,
    #[arg(long)]
    pub sourcemap: bool,
    #[arg(long)]
    pub dev_mode: bool,
    #[arg(long)]
    pub external_deps: bool,
    #[arg(long, default_value = "")]
    pub build_mode: String,
}

impl BundleSettings {
    pub fn effective_build_mode(&self) -> &'static str {
        match self.build_mode.as_str() {
            "bundle" => "bundle",
            "lib" => "lib",
            "dev" => "dev",
            _ if self.dev_mode => "dev",
            _ if self.external_deps => "lib",
            _ => "bundle",
        }
    }
}

pub struct BundlerSetup {
    pub options: BundlerOptions,
    pub plugins: Vec<Arc<dyn Pluginable>>,
    pub trackers: Vec<Arc<PluginUsageTracker>>,
    pub workspace_plugin: Arc<WorkspacePlugin>,
    pub is_dir_output: bool,
    pub is_prebundle_dir: bool,
    pub declared_entry_stems: Vec<String>,
}

pub async fn bundle_to_output(
    manifest_path: &Path,
    out_path: &Path,
    settings: &BundleSettings,
    registry: &PluginRegistry,
) -> Result<()> {
    bundle_to_output_in_cwd(
        &env::current_dir()?,
        manifest_path,
        out_path,
        settings,
        registry,
    )
    .await
}

pub async fn bundle_to_output_in_cwd(
    cwd: &Path,
    manifest_path: &Path,
    out_path: &Path,
    settings: &BundleSettings,
    registry: &PluginRegistry,
) -> Result<()> {
    let manifest = OxcManifest::from_file(manifest_path)?;
    let raw_stem = out_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bundle");
    let entry_name = if settings.dir_output {
        raw_stem
            .strip_suffix("_rolldown_bundle")
            .or_else(|| raw_stem.strip_suffix("_prebundle"))
            .unwrap_or(raw_stem)
    } else {
        raw_stem
    };
    let setup = build_bundler_setup_with_manifest_path(
        &manifest,
        Some(manifest_path.to_path_buf()),
        settings,
        FileOrigin::ExecRoot(cwd),
        cwd,
        entry_name,
        registry,
    )?;
    let trackers = setup.trackers;
    let ws_plugin = setup.workspace_plugin;
    let is_dir = setup.is_dir_output;
    let is_prebundle_dir = setup.is_prebundle_dir;
    let declared_entry_stems = setup.declared_entry_stems;
    let mut bundler = Bundler::with_plugins(setup.options, setup.plugins)
        .map_err(|e| anyhow!("{}", format_diagnostics(&e, cwd)))?;
    let output = bundler
        .generate()
        .await
        .map_err(|e| anyhow!("{}", format_diagnostics(&e, cwd)))?;
    check_unresolved_import_warnings(&output.warnings, cwd)?;
    verify_plugin_usage(&trackers)?;
    if !settings.external_deps {
        ws_plugin.verify_root_libs_reached()?;
        ws_plugin.verify_direct_prebundled_deps(&manifest.direct_prebundled_deps)?;
    } else {
        verify_prebundle_outputs(
            &manifest.label,
            settings.sourcemap,
            is_prebundle_dir,
            &declared_entry_stems,
            &output.assets,
        )?;
    }
    if is_dir {
        fs::create_dir_all(out_path)?;
        write_assets_to_dir(&output.assets, out_path)?;
        if settings.copy_static_files {
            copy_manifest_static_files(cwd, &manifest, &output.assets, out_path)?;
        }
        return Ok(());
    }
    write_single_chunk_output(&manifest.label, settings.sourcemap, &output, out_path)
}

pub async fn generate_in_memory(
    cwd: &Path,
    manifest: &OxcManifest,
    settings: &BundleSettings,
    entry_name: &str,
    registry: &PluginRegistry,
) -> Result<BundleOutput> {
    let setup = build_bundler_setup_with_manifest_path(
        manifest,
        None,
        settings,
        FileOrigin::ExecRoot(cwd),
        cwd,
        entry_name,
        registry,
    )?;
    let trackers = setup.trackers;
    let ws_plugin = setup.workspace_plugin;
    let mut bundler = Bundler::with_plugins(setup.options, setup.plugins)
        .map_err(|e| anyhow!("{}", format_diagnostics(&e, cwd)))?;
    let output = bundler
        .generate()
        .await
        .map_err(|e| anyhow!("{}", format_diagnostics(&e, cwd)))?;
    check_unresolved_import_warnings(&output.warnings, cwd)?;
    verify_plugin_usage(&trackers)?;
    if !settings.external_deps {
        ws_plugin.verify_root_libs_reached()?;
    }
    Ok(output)
}

pub fn build_bundler_setup_with_manifest_path(
    manifest: &OxcManifest,
    manifest_path: Option<PathBuf>,
    settings: &BundleSettings,
    origin: FileOrigin<'_>,
    cwd: &Path,
    entry_name: &str,
    registry: &PluginRegistry,
) -> Result<BundlerSetup> {
    match manifest.platform.as_str() {
        "" | "browser" | "node" => {}
        other => bail!(
            "{}: unsupported `platform` '{}' (expected \"browser\" or \"node\")",
            manifest.label,
            other
        ),
    }
    let is_node = !settings.external_deps && manifest.is_node_platform();
    let is_prebundle_dir = settings.external_deps
        && (settings.dir_output
            || settings.chunks
            || !manifest.entries.is_empty()
            || !manifest.exports.is_empty());
    let is_dir = is_prebundle_dir
        || settings.dir_output
        || settings.chunks
        || !manifest.entries.is_empty()
        || manifest.entry.is_empty();
    let mut ws_cfg = manifest.to_workspace_config(settings.dev_mode, settings.external_deps);
    ws_cfg.manifest_path = manifest_path;
    ws_cfg.dir_output = is_dir;
    ws_cfg.build_mode = settings.effective_build_mode().to_string();
    let ws_plugin = Arc::new(WorkspacePlugin::new(&ws_cfg, origin)?);
    let short_by_fs = ws_plugin.short_by_fs_map();
    let format = if is_prebundle_dir {
        if !settings.format.is_empty() && settings.format != "esm" {
            bail!(
                "{}: library prebundling requires ESM output format (got '{}')",
                manifest.label,
                settings.format
            );
        }
        OutputFormat::Esm
    } else {
        let fmt = parse_output_format(&settings.format, is_dir, is_node)?;
        if is_node && matches!(fmt, OutputFormat::Iife) {
            bail!(
                "{}: `format = \"iife\"` is not supported when `platform = \"node\"` (use \"esm\" or \"cjs\")",
                manifest.label
            );
        }
        fmt
    };
    let (input, declared_entry_stems) =
        resolve_bundle_inputs(manifest, settings, is_prebundle_dir, &ws_plugin, entry_name)?;

    let mut plugins: Vec<Arc<dyn Pluginable>> = Vec::new();
    let mut trackers: Vec<Arc<PluginUsageTracker>> = Vec::new();
    let mut define_entries = Vec::new();
    let mut jsx_entries = Vec::new();
    let mut excluded_lib_short_paths = FxHashSet::default();
    let mut prebundled_define_skips = FxHashSet::default();
    // Push library-scoped plugins BEFORE bundle plugins so libraries always own first crack at
    // their own files, while collecting every library-owned short path to exclude from bundle plugins.
    for scope in &manifest.scopes {
        let allowed: FxHashSet<String> = scope
            .srcs
            .iter()
            .chain(scope.assets.iter())
            .map(|p| norm_short_path(p))
            .collect();
        let watched: FxHashSet<String> = scope
            .plugin_inputs
            .iter()
            .map(|p| norm_short_path(p))
            .collect();
        for spec in &scope.plugins {
            let inst = registry.instantiate_scoped(
                &spec.plugin,
                &spec.options,
                PluginScope {
                    label: scope.label.clone(),
                    allowed_short_paths: allowed.clone(),
                    watched_short_paths: watched.clone(),
                },
                Arc::clone(&short_by_fs),
                spec.track_usage,
            )?;
            plugins.push(inst.plugin);
            if let Some(t) = inst.tracker {
                trackers.push(t);
            }
        }
        if !scope.define.is_empty() {
            define_entries.push(ScopeDefineEntry {
                label: scope.label.clone(),
                allowed_short_paths: scope.srcs.iter().map(|p| norm_short_path(p)).collect(),
                defines: scope.define.clone(),
            });
        }
        let jsx_cfg = scope.jsx_config();
        if !jsx_cfg.is_empty() {
            jsx_entries.push(ScopeJsxEntry {
                label: scope.label.clone(),
                allowed_short_paths: scope.srcs.iter().map(|p| norm_short_path(p)).collect(),
                config: jsx_cfg,
            });
        }
        collect_scope_owned_paths(scope, &short_by_fs, true, &mut excluded_lib_short_paths);
        if scope.prebundled {
            collect_scope_owned_paths(scope, &short_by_fs, false, &mut prebundled_define_skips);
        }
    }
    for spec in &manifest.bundle_plugins {
        let inst = registry.instantiate_bundle(
            &spec.plugin,
            &spec.options,
            BundleScope {
                label: manifest.label.clone(),
                excluded_lib_short_paths: excluded_lib_short_paths.clone(),
            },
            Arc::clone(&short_by_fs),
            spec.track_usage,
        )?;
        plugins.push(inst.plugin);
        if let Some(t) = inst.tracker {
            trackers.push(t);
        }
    }
    if !jsx_entries.is_empty() {
        let jsx_plugin = ScopeJsxPlugin::new(&jsx_entries, Arc::clone(&short_by_fs))?;
        if !jsx_plugin.is_empty() {
            plugins.push(Arc::new(jsx_plugin));
        }
    }
    // Always route manifest `define` through `ScopedDefinePlugin` in both prod and dev builds so
    // bundle defines never override library defines or rewrite prebundled library artifacts.
    let bundle_define_entry = (!manifest.define.is_empty()).then(|| BundleDefineEntry {
        label: manifest.label.clone(),
        defines: manifest.define.clone(),
        skip_short_paths: prebundled_define_skips,
    });
    if !define_entries.is_empty() || bundle_define_entry.is_some() {
        let define_plugin = ScopedDefinePlugin::new_with_bundle_defines(
            &define_entries,
            bundle_define_entry.as_ref(),
            Arc::clone(&short_by_fs),
        )?;
        if !define_plugin.is_empty() {
            plugins.push(Arc::new(define_plugin));
        }
    }
    plugins.push(Arc::clone(&ws_plugin) as Arc<dyn Pluginable>);
    let options = build_bundler_options(
        manifest,
        settings,
        is_prebundle_dir,
        is_node,
        cwd,
        input,
        format,
        short_by_fs,
    )?;
    Ok(BundlerSetup {
        options,
        plugins,
        trackers,
        workspace_plugin: ws_plugin,
        is_dir_output: is_dir,
        is_prebundle_dir,
        declared_entry_stems,
    })
}

fn collect_scope_owned_paths(
    scope: &ScopeSpec,
    short_by_fs: &FxHashMap<PathBuf, String>,
    include_assets: bool,
    out: &mut FxHashSet<String>,
) {
    out.extend(scope.srcs.iter().map(|p| norm_short_path(p)));
    out.extend(scope.prebundle_files.iter().map(|p| norm_short_path(p)));
    out.extend(scope.exports.values().map(|p| norm_short_path(p)));
    if include_assets {
        out.extend(scope.assets.iter().map(|p| norm_short_path(p)));
    }
    for pb_dir in &scope.prebundle_dirs {
        let trimmed = pb_dir.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let prefix = format!("{trimmed}/");
        for short in short_by_fs.values() {
            if short.starts_with(&prefix) {
                out.insert(short.clone());
            }
        }
    }
}

fn resolve_bundle_inputs(
    manifest: &OxcManifest,
    settings: &BundleSettings,
    is_prebundle_dir: bool,
    ws_plugin: &WorkspacePlugin,
    entry_name: &str,
) -> Result<(Option<Vec<InputItem>>, Vec<String>)> {
    if !manifest.entries.is_empty() {
        let mut items = Vec::with_capacity(manifest.entries.len());
        let mut stems = Vec::with_capacity(manifest.entries.len());
        for (name, short_path) in &manifest.entries {
            let fs_path = ws_plugin.entry_fs_path(short_path)?;
            stems.push(name.clone());
            items.push(InputItem {
                name: Some(name.clone()),
                import: fs_path.to_string_lossy().into_owned(),
            });
        }
        return Ok((Some(items), stems));
    }
    if settings.external_deps && !manifest.exports.is_empty() {
        let mut items = Vec::new();
        let mut stems = Vec::new();
        let mut seen_stems: FxHashMap<String, String> = FxHashMap::default();
        let mut seen_files: FxHashSet<String> = FxHashSet::default();
        for short_path in manifest.exports.values() {
            if !is_code_export_path(short_path) {
                continue;
            }
            let norm = short_path
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_string();
            if !seen_files.insert(norm.clone()) {
                continue;
            }
            let stem = prebundle_entry_stem(&norm, &manifest.package_name);
            if let Some(prev) = seen_stems.insert(stem.clone(), norm.clone()) {
                bail!(
                    "{}: colliding prebundle entry stem '{stem}.mjs' for '{prev}' and '{norm}'",
                    manifest.label
                );
            }
            let fs_path = ws_plugin.entry_fs_path(&norm)?;
            stems.push(stem.clone());
            items.push(InputItem {
                name: Some(stem),
                import: fs_path.to_string_lossy().into_owned(),
            });
        }
        if items.is_empty() {
            bail!(
                "{}: prebundled `exports` must declare at least one code export",
                manifest.label
            );
        }
        return Ok((Some(items), stems));
    }
    if !manifest.entry.is_empty() {
        let fs_path = ws_plugin.entry_fs_path(&manifest.entry)?;
        let stem = if is_prebundle_dir {
            prebundle_entry_stem(&manifest.entry, &manifest.package_name)
        } else {
            entry_name.to_string()
        };
        return Ok((
            Some(vec![InputItem {
                name: Some(stem.clone()),
                import: fs_path.to_string_lossy().into_owned(),
            }]),
            vec![stem],
        ));
    }
    Ok((None, Vec::new()))
}

fn is_code_export_path(short_path: &str) -> bool {
    let lower = short_path.to_ascii_lowercase();
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") {
        return false;
    }
    matches!(
        Path::new(&lower).extension().and_then(|e| e.to_str()),
        Some("ts" | "tsx" | "mts" | "js" | "jsx" | "mjs" | "cjs")
    )
}

fn verify_prebundle_outputs(
    label: &str,
    sourcemap: bool,
    is_prebundle_dir: bool,
    declared_entry_stems: &[String],
    assets: &[Output],
) -> Result<()> {
    let expected_entries: FxHashSet<String> = declared_entry_stems
        .iter()
        .map(|s| {
            if is_prebundle_dir {
                format!("{s}.mjs")
            } else {
                format!("{s}.js")
            }
        })
        .collect();
    let mut unexpected = Vec::new();
    for out in assets {
        match out {
            Output::Chunk(chunk) => {
                if chunk.is_entry
                    && !expected_entries.is_empty()
                    && !expected_entries.contains(chunk.filename.as_str())
                {
                    unexpected.push(chunk.filename.to_string());
                }
            }
            Output::Asset(asset) => {
                if !(sourcemap && asset.filename.ends_with(".map")) {
                    unexpected.push(asset.filename.to_string());
                }
            }
        }
    }
    if !unexpected.is_empty() {
        unexpected.sort();
        bail!(
            "{label}: library prebundling emitted unexpected extra asset(s): {} — prebundled libraries may only emit declared entry chunks, shared/lazy chunks, and sourcemaps",
            unexpected.join(", ")
        );
    }
    Ok(())
}

pub fn check_unresolved_import_warnings(warnings: &[BuildDiagnostic], cwd: &Path) -> Result<()> {
    let unresolved: Vec<&BuildDiagnostic> = warnings
        .iter()
        .filter(|d| matches!(d.kind(), EventKind::UnresolvedImport))
        .collect();
    if unresolved.is_empty() {
        return Ok(());
    }
    let opts = DiagnosticOptions {
        cwd: cwd.to_path_buf(),
    };
    let diagnostics: Vec<Diagnostic> = unresolved
        .into_iter()
        .map(|d| d.to_diagnostic_with(&opts))
        .collect();
    let rendered = Diagnostic::render_batch(&diagnostics, false)
        .into_iter()
        .map(|r| r.message)
        .collect::<Vec<_>>()
        .join("\n\n");
    bail!("{rendered}")
}

pub fn format_diagnostics(errs: &[BuildDiagnostic], cwd: &Path) -> String {
    let opts = DiagnosticOptions {
        cwd: cwd.to_path_buf(),
    };
    let diagnostics: Vec<Diagnostic> = errs.iter().map(|d| d.to_diagnostic_with(&opts)).collect();
    Diagnostic::render_batch(&diagnostics, false)
        .into_iter()
        .map(|r| r.message)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn write_assets_to_dir(assets: &[Output], out_dir: &Path) -> Result<()> {
    for asset in assets {
        let dest = out_dir.join(asset.filename());
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, asset.content_as_bytes())?;
    }
    Ok(())
}

fn copy_manifest_static_files(
    cwd: &Path,
    manifest: &OxcManifest,
    emitted: &[Output],
    out_dir: &Path,
) -> Result<()> {
    if manifest.static_files.is_empty() {
        return Ok(());
    }
    let emitted_names: FxHashSet<&str> = emitted.iter().map(|a| a.filename()).collect();
    let exec_by_short: FxHashMap<&str, &str> = manifest
        .files
        .iter()
        .map(|f| (f.short_path.as_str(), f.exec_path.as_str()))
        .collect();
    for (rel_path, short_path) in &manifest.static_files {
        if emitted_names.contains(rel_path.as_str()) {
            continue;
        }
        let Some(exec_path) = exec_by_short.get(short_path.as_str()) else {
            continue;
        };
        let src = cwd.join(exec_path);
        let dest = out_dir.join(rel_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dest)?;
    }
    Ok(())
}

fn write_single_chunk_output(
    label: &str,
    sourcemap: bool,
    output: &BundleOutput,
    out_path: &Path,
) -> Result<()> {
    let entry_chunk = output
        .assets
        .iter()
        .find_map(|a| match a {
            Output::Chunk(c) if c.is_entry => Some(c),
            _ => None,
        })
        .ok_or_else(|| anyhow!("Rolldown produced no entry chunk for {label}"))?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out_path, entry_chunk.code.as_bytes())?;
    if sourcemap {
        let map_bytes = output
            .assets
            .iter()
            .find_map(|a| match a {
                Output::Asset(asset) if asset.filename.ends_with(".map") => {
                    Some(asset.source.as_bytes().to_vec())
                }
                _ => None,
            })
            .or_else(|| {
                entry_chunk
                    .map
                    .as_ref()
                    .map(|m| m.to_json_string().into_bytes())
            })
            .ok_or_else(|| anyhow!("Rolldown produced no sourcemap for {label}"))?;
        fs::write(
            PathBuf::from(format!("{}.map", out_path.display())),
            map_bytes,
        )?;
    }
    Ok(())
}

fn parse_output_format(raw: &str, _is_dir: bool, _is_node: bool) -> Result<OutputFormat> {
    match raw {
        "" | "esm" => Ok(OutputFormat::Esm),
        "iife" => Ok(OutputFormat::Iife),
        "cjs" => Ok(OutputFormat::Cjs),
        other => bail!("unsupported bundle format '{other}' (expected esm, cjs, or iife)"),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_bundler_options(
    manifest: &OxcManifest,
    settings: &BundleSettings,
    is_prebundle_dir: bool,
    is_node: bool,
    cwd: &Path,
    input: Option<Vec<InputItem>>,
    format: OutputFormat,
    sm_map: Arc<FxHashMap<PathBuf, String>>,
) -> Result<BundlerOptions> {
    let node_env = if settings.dev_mode {
        "\"development\""
    } else {
        "\"production\""
    };
    let sourcemap_path_transform = settings.sourcemap.then(|| {
        SourceMapPathTransform::new(Arc::new(move |source: &str, sm_path: &str| {
            let joined = Path::new(sm_path)
                .parent()
                .unwrap_or(Path::new(""))
                .join(source);
            let resolved = normalize_lexically(&joined);
            let mapped = sm_map
                .get(&resolved)
                .or_else(|| fs::canonicalize(&joined).ok().and_then(|c| sm_map.get(&c)))
                .cloned()
                .unwrap_or_else(|| clean_source_path(source));
            Box::pin(async move { Ok(mapped) })
        }))
    });
    let define = (!settings.external_deps && !is_node)
        .then(|| once(("process.env.NODE_ENV".to_string(), node_env.to_string())).collect());
    let target =
        (!settings.external_deps && !manifest.target.is_empty() && manifest.target != "esnext")
            .then(|| Either::Left(manifest.target.clone()));
    let jsx = Some(Either::Right(JsxOptions {
        development: Some(settings.dev_mode),
        refresh: None,
        ..Default::default()
    }));
    let code_splitting = is_prebundle_dir || settings.chunks || manifest.entries.len() > 1;
    let (entry_filenames, chunk_filenames) =
        if is_prebundle_dir || matches!(format, OutputFormat::Esm) {
            ("[name].mjs", "chunk-[hash].mjs")
        } else if matches!(format, OutputFormat::Cjs) {
            ("[name].cjs", "chunk-[hash].cjs")
        } else {
            ("[name].js", "chunk-[hash].js")
        };
    Ok(BundlerOptions {
        input,
        cwd: Some(cwd.to_path_buf()),
        platform: Some(if settings.external_deps {
            Platform::Neutral
        } else if is_node {
            Platform::Node
        } else {
            Platform::Browser
        }),
        format: Some(format),
        code_splitting: Some(CodeSplittingMode::Bool(code_splitting)),
        minify: Some(RawMinifyOptions::Bool(settings.minify)),
        keep_names: is_node.then_some(true),
        sourcemap: settings.sourcemap.then_some(SourceMapType::File),
        sourcemap_path_transform,
        entry_filenames: Some(entry_filenames.to_string().into()),
        chunk_filenames: Some(chunk_filenames.to_string().into()),
        define,
        tsconfig: Some(TsConfig::Auto(false)),
        transform: Some(BundlerTransformOptions {
            target,
            jsx,
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn clean_source_path(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    for marker in ["bazel-out/", "buck-out/"] {
        if let Some(idx) = norm.find(marker) {
            let after = &norm[idx + marker.len()..];
            if let Some(bin_idx) = after.find("/bin/") {
                return after[bin_idx + 5..].to_string();
            }
        }
    }
    norm.trim_start_matches("../")
        .trim_start_matches("./")
        .to_string()
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.push("..");
                } else {
                    out.pop();
                }
            }
            Component::Normal(c) => out.push(c),
        }
    }
    out
}
