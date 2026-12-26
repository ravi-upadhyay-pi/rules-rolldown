// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::css_extract::extract_css_refs;
use crate::js_extract::{extract_js_ts, has_jsx_extension, source_type_for_path};
use crate::manifest::{DepCheckManifest, DirectDepSpec};
use anyhow::{anyhow, Context, Result};
use oxc_resolve::{
    is_relative_specifier, split_specifier, strip_workspace_prefix, ModuleMappings, PackageExports,
    ResolveError, ResolveMode, ResolveOptions, ResolvedTarget, TargetScope,
};
use rustc_hash::FxHashSet;
use std::fs;
use std::path::Path;

const VALID_JSX_MODES: &[&str] = &[
    "react-jsx",
    "react-jsxdev",
    "react",
    "preserve",
    "react-native",
];
const VALID_PLATFORMS: &[&str] = &["", "browser", "node"];
const NODE_BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "sqlite",
    "stream",
    "string_decoder",
    "sys",
    "test",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

fn is_node_builtin(spec: &str) -> bool {
    if spec.starts_with("node:") {
        return true;
    }
    let base = spec.split('/').next().unwrap_or(spec);
    NODE_BUILTINS.contains(&base)
}

/// Summary returned when `check_manifest` succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSummary {
    pub checked_js_files: usize,
    pub checked_css_files: usize,
    pub credited_deps: Vec<String>,
}

/// Reads a JSON manifest from disk, runs all depcheck invariants, and writes `stamp_path` on pass.
pub fn run_from_manifest_file(manifest_path: &Path, stamp_path: &Path) -> Result<()> {
    let raw = fs::read_to_string(manifest_path).with_context(|| {
        format!(
            "oxc_depcheck: failed to read manifest '{}'",
            manifest_path.display()
        )
    })?;
    let manifest: DepCheckManifest = serde_json::from_str(&raw).with_context(|| {
        format!(
            "oxc_depcheck: failed to parse manifest '{}'",
            manifest_path.display()
        )
    })?;
    check_manifest(&manifest, Path::new("."))?;
    if let Some(parent) = stamp_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).with_context(|| {
                format!(
                    "oxc_depcheck: failed to create stamp dir '{}'",
                    parent.display()
                )
            })?;
        }
    }
    fs::write(stamp_path, "ok\n").with_context(|| {
        format!(
            "oxc_depcheck: failed to write stamp '{}'",
            stamp_path.display()
        )
    })?;
    Ok(())
}

/// Runs all metadata-only dependency, `exports`, platform, ambient `.d.ts`, and JSX checks.
///
/// Only reads direct `srcs` and direct `.css` `assets` relative to `exec_root`.
pub fn check_manifest(manifest: &DepCheckManifest, exec_root: &Path) -> Result<CheckSummary> {
    let ctx = CheckContext::build(manifest)?;
    let mut state = CheckState::new(ctx.deps.len());

    for src in &manifest.srcs {
        let Some(source_type) = source_type_for_path(&src.short_path) else {
            continue;
        };
        if has_jsx_extension(&src.short_path) {
            state.has_jsx_ext = true;
        }
        let disk_path = resolve_exec_path(exec_root, &src.exec_path, &src.short_path);
        let content = fs::read_to_string(&disk_path).with_context(|| {
            format!(
                "{}: failed to read direct source '{}' ('{}')",
                manifest.label,
                src.short_path,
                disk_path.display()
            )
        })?;
        let extracted = extract_js_ts(
            &src.short_path,
            &content,
            source_type,
            manifest.is_ambient_dts,
        );
        state.checked_js_files += 1;
        state.errors.extend(extracted.errors);
        if extracted.has_jsx_syntax {
            state.has_jsx_syntax = true;
            if state.first_jsx_site.is_none() {
                state.first_jsx_site = Some((
                    src.short_path.clone(),
                    extracted.first_jsx_line.unwrap_or(1),
                ));
            }
        }
        for imp in extracted.imports {
            let spec = if imp.force_relative
                && !is_relative_specifier(&imp.specifier)
                && strip_workspace_prefix(&imp.specifier, &ctx.options.workspace_prefix).is_none()
            {
                format!("./{}", imp.specifier)
            } else {
                imp.specifier
            };
            ctx.resolve_reference(
                &spec,
                Some(&src.short_path),
                imp.line,
                ResolveMode::JsTs,
                &mut state,
            );
        }
    }

    for asset in &manifest.assets {
        if !asset.short_path.to_ascii_lowercase().ends_with(".css") {
            continue;
        }
        let disk_path = resolve_exec_path(exec_root, &asset.exec_path, &asset.short_path);
        let content = fs::read_to_string(&disk_path).with_context(|| {
            format!(
                "{}: failed to read direct CSS asset '{}' ('{}')",
                manifest.label,
                asset.short_path,
                disk_path.display()
            )
        })?;
        state.checked_css_files += 1;
        for css_ref in extract_css_refs(&content) {
            ctx.resolve_reference(
                &css_ref.specifier,
                Some(&asset.short_path),
                css_ref.line,
                ResolveMode::CssOrHtml,
                &mut state,
            );
        }
    }

    ctx.check_jsx(&mut state);
    ctx.check_unused_and_keep_deps(&mut state);

    if !state.errors.is_empty() {
        return Err(anyhow!(
            "{}: OxcDepCheck failed with {} error(s):\n  - {}",
            manifest.label,
            state.errors.len(),
            state.errors.join("\n  - ")
        ));
    }

    let credited_deps = ctx
        .deps
        .iter()
        .enumerate()
        .filter(|&(i, _)| state.used_deps[i])
        .map(|(_, d)| d.label.clone())
        .collect();
    Ok(CheckSummary {
        checked_js_files: state.checked_js_files,
        checked_css_files: state.checked_css_files,
        credited_deps,
    })
}

fn resolve_exec_path(exec_root: &Path, exec_path: &str, short_path: &str) -> std::path::PathBuf {
    let raw = if exec_path.is_empty() {
        short_path
    } else {
        exec_path
    };
    exec_root.join(raw)
}

struct CompiledDep {
    label: String,
    scope: TargetScope,
    virtual_modules: FxHashSet<String>,
    virtual_module_prefixes: Vec<String>,
    is_ambient_dts: bool,
    is_harness_or_runtime: bool,
    node_module_name: Option<String>,
    is_virtual_contract_only: bool,
}

struct CheckContext {
    label: String,
    platform: String,
    jsx: Option<String>,
    jsx_import_source: Option<String>,
    options: ResolveOptions,
    self_scope: TargetScope,
    attached_virtual_modules: FxHashSet<String>,
    attached_virtual_module_prefixes: Vec<String>,
    deps: Vec<CompiledDep>,
    keep_deps: FxHashSet<String>,
}

struct CheckState {
    checked_js_files: usize,
    checked_css_files: usize,
    has_jsx_syntax: bool,
    has_jsx_ext: bool,
    first_jsx_site: Option<(String, usize)>,
    used_deps: Vec<bool>,
    errors: Vec<String>,
}

impl CheckState {
    fn new(dep_count: usize) -> Self {
        Self {
            checked_js_files: 0,
            checked_css_files: 0,
            has_jsx_syntax: false,
            has_jsx_ext: false,
            first_jsx_site: None,
            used_deps: vec![false; dep_count],
            errors: Vec::new(),
        }
    }
}

enum ResolveAttempt {
    ResolvedSelf,
    ResolvedVirtual(Option<usize>),
    ResolvedDep(usize),
    BoundaryError(ResolveError),
    HardError(String),
    Unresolved,
}

impl CheckContext {
    fn build(manifest: &DepCheckManifest) -> Result<Self> {
        if !VALID_PLATFORMS.contains(&manifest.platform.as_str()) {
            return Err(anyhow!(
                "{}: unsupported `platform` '{}' (expected one of: browser, node)",
                manifest.label,
                manifest.platform
            ));
        }
        if let Some(jsx) = manifest.jsx.as_deref() {
            if !VALID_JSX_MODES.contains(&jsx) {
                return Err(anyhow!(
                    "{}: unsupported `jsx` mode '{}' (expected one of: {})",
                    manifest.label,
                    jsx,
                    VALID_JSX_MODES.join(", ")
                ));
            }
        }
        let own_paths = manifest
            .srcs
            .iter()
            .chain(manifest.assets.iter())
            .map(|f| f.short_path.clone());
        let self_scope = TargetScope::new(
            &manifest.label,
            own_paths,
            [],
            ModuleMappings::default(),
            [],
            None,
        );
        let mut deps = Vec::with_capacity(manifest.deps.len());
        let mut dep_labels = FxHashSet::default();
        for dep in &manifest.deps {
            dep_labels.insert(dep.label.as_str());
            deps.push(compile_dep(dep)?);
        }
        let mut keep_deps = FxHashSet::default();
        for kept in &manifest.keep_deps {
            if !dep_labels.contains(kept.as_str()) {
                return Err(anyhow!(
                    "{}: `keep_deps` entry '{}' is not in `deps`",
                    manifest.label,
                    kept
                ));
            }
            keep_deps.insert(kept.clone());
        }
        let mut attached_prefixes: Vec<String> = manifest
            .attached_virtual_module_prefixes
            .iter()
            .filter(|p| !p.is_empty())
            .cloned()
            .collect();
        attached_prefixes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        Ok(Self {
            label: manifest.label.clone(),
            platform: manifest.platform.clone(),
            jsx: manifest.jsx.clone(),
            jsx_import_source: manifest.jsx_import_source.clone(),
            options: ResolveOptions {
                reject_sibling_ambiguity: true,
                workspace_prefix: manifest.workspace_name.clone(),
            },
            self_scope,
            attached_virtual_modules: manifest
                .attached_virtual_modules
                .iter()
                .filter(|m| !m.is_empty())
                .cloned()
                .collect(),
            attached_virtual_module_prefixes: attached_prefixes,
            deps,
            keep_deps,
        })
    }

    fn resolve_reference(
        &self,
        raw_spec: &str,
        importer: Option<&str>,
        line: usize,
        mode: ResolveMode,
        state: &mut CheckState,
    ) {
        let loc = match importer {
            Some(file) => format!("{file}:{line}"),
            None => self.label.clone(),
        };
        let split = split_specifier(raw_spec);
        if self.platform == "node" && is_node_builtin(split.path) {
            return;
        }
        if self.platform != "node" && split.path.starts_with("node:") {
            state.errors.push(format!(
                "{loc}: Node.js built-in '{raw_spec}' is not allowed on browser target {}; set `platform = \"node\"` if this library targets Node.js",
                self.label
            ));
            return;
        }
        match self.try_resolve_specifier(raw_spec, importer, mode) {
            ResolveAttempt::ResolvedSelf => {}
            ResolveAttempt::ResolvedVirtual(Some(dep_idx)) => state.used_deps[dep_idx] = true,
            ResolveAttempt::ResolvedVirtual(None) => {}
            ResolveAttempt::ResolvedDep(dep_idx) => state.used_deps[dep_idx] = true,
            ResolveAttempt::BoundaryError(err) => state.errors.push(format!("{loc}: {err}")),
            ResolveAttempt::HardError(msg) => state.errors.push(format!("{loc}: {msg}")),
            ResolveAttempt::Unresolved => {
                state.errors.push(format!(
                    "{loc}: cannot resolve import '{raw_spec}' in `self` or direct `deps` of {}; add the owning target to `deps` or declare a virtual-module contract plugin",
                    self.label
                ));
            }
        }
    }

    fn try_resolve_specifier(
        &self,
        raw_spec: &str,
        importer: Option<&str>,
        mode: ResolveMode,
    ) -> ResolveAttempt {
        let split = split_specifier(raw_spec);
        match self
            .self_scope
            .resolve_specifier(&split, importer, mode, &self.options, false)
        {
            Ok(Some(_)) => return ResolveAttempt::ResolvedSelf,
            Ok(None) => {}
            Err(err) => return ResolveAttempt::HardError(err.to_string()),
        }
        if let Some(attempt) = self.match_virtual_module(split.path, raw_spec) {
            return attempt;
        }
        let mut matches: Vec<(usize, ResolvedTarget)> = Vec::new();
        let mut boundary_errors: Vec<ResolveError> = Vec::new();
        for (idx, dep) in self.deps.iter().enumerate() {
            if let Some(pkg) = dep.node_module_name.as_deref() {
                if split.path == pkg
                    || (split.path.starts_with(pkg)
                        && split.path.as_bytes().get(pkg.len()) == Some(&b'/'))
                {
                    matches.push((idx, ResolvedTarget::BareModule(split.path.to_string())));
                }
                continue;
            }
            match dep
                .scope
                .resolve_specifier(&split, importer, mode, &self.options, true)
            {
                Ok(Some(target)) => matches.push((idx, target)),
                Ok(None) => {}
                Err(err @ ResolveError::ExportsBoundaryViolation { .. }) => {
                    boundary_errors.push(err);
                }
                Err(err) => return ResolveAttempt::HardError(err.to_string()),
            }
        }
        if matches.len() == 1 {
            return ResolveAttempt::ResolvedDep(matches[0].0);
        }
        if matches.len() > 1 {
            let desc: Vec<String> = matches
                .iter()
                .map(|(idx, target)| match target {
                    ResolvedTarget::File(f) => format!("{} ({f})", self.deps[*idx].label),
                    ResolvedTarget::DirEntry { candidate, .. } => {
                        format!("{} ({candidate})", self.deps[*idx].label)
                    }
                    ResolvedTarget::BareModule(m) => format!("{} ({m})", self.deps[*idx].label),
                })
                .collect();
            return ResolveAttempt::HardError(format!(
                "ambiguous import '{raw_spec}' matches multiple direct deps: {}",
                desc.join(", ")
            ));
        }
        if let Some(err) = boundary_errors.into_iter().next() {
            return ResolveAttempt::BoundaryError(err);
        }
        ResolveAttempt::Unresolved
    }

    fn match_virtual_module(&self, spec_path: &str, raw_spec: &str) -> Option<ResolveAttempt> {
        let exact_deps: Vec<usize> = self
            .deps
            .iter()
            .enumerate()
            .filter_map(|(i, d)| d.virtual_modules.contains(spec_path).then_some(i))
            .collect();
        if exact_deps.len() == 1 {
            return Some(ResolveAttempt::ResolvedVirtual(Some(exact_deps[0])));
        }
        if exact_deps.len() > 1 {
            let labels: Vec<&str> = exact_deps
                .iter()
                .map(|&i| self.deps[i].label.as_str())
                .collect();
            return Some(ResolveAttempt::HardError(format!(
                "ambiguous virtual module '{raw_spec}' declared by multiple direct deps: {}",
                labels.join(", ")
            )));
        }
        if self.attached_virtual_modules.contains(spec_path) {
            return Some(ResolveAttempt::ResolvedVirtual(None));
        }
        let mut best_len = 0usize;
        let mut best_deps: Vec<usize> = Vec::new();
        for (i, dep) in self.deps.iter().enumerate() {
            if let Some(prefix) = dep
                .virtual_module_prefixes
                .iter()
                .find(|p| spec_path.starts_with(p.as_str()))
            {
                if prefix.len() > best_len {
                    best_len = prefix.len();
                    best_deps.clear();
                    best_deps.push(i);
                } else if prefix.len() == best_len {
                    best_deps.push(i);
                }
            }
        }
        if best_deps.len() == 1 {
            return Some(ResolveAttempt::ResolvedVirtual(Some(best_deps[0])));
        }
        if best_deps.len() > 1 {
            let labels: Vec<&str> = best_deps
                .iter()
                .map(|&i| self.deps[i].label.as_str())
                .collect();
            return Some(ResolveAttempt::HardError(format!(
                "ambiguous virtual module prefix for '{raw_spec}' declared by multiple direct deps: {}",
                labels.join(", ")
            )));
        }
        if self
            .attached_virtual_module_prefixes
            .iter()
            .any(|p| spec_path.starts_with(p.as_str()))
        {
            return Some(ResolveAttempt::ResolvedVirtual(None));
        }
        None
    }

    fn check_jsx(&self, state: &mut CheckState) {
        if state.has_jsx_syntax && self.jsx.is_none() {
            let site = match &state.first_jsx_site {
                Some((file, line)) => format!("{file}:{line}"),
                None => self.label.clone(),
            };
            state.errors.push(format!(
                "{site}: JSX syntax is present in direct `srcs`, but target {} has no `jsx` configured in `tsconfig` or attached `plugins`",
                self.label
            ));
            return;
        }
        let is_automatic = matches!(self.jsx.as_deref(), Some("react-jsx" | "react-jsxdev"));
        if !is_automatic || (!state.has_jsx_syntax && !state.has_jsx_ext) {
            return;
        }
        let source = self
            .jsx_import_source
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("react");
        let prod_spec = format!("{source}/jsx-runtime");
        let dev_spec = format!("{source}/jsx-dev-runtime");
        let prod_res = self.try_resolve_specifier(&prod_spec, None, ResolveMode::JsTs);
        let dev_res = self.try_resolve_specifier(&dev_spec, None, ResolveMode::JsTs);

        let mut credited_any = false;
        let mut prod_ok = false;
        let mut dev_ok = false;
        let mut boundary_or_hard: Vec<String> = Vec::new();
        for (res, ok_slot) in [(prod_res, &mut prod_ok), (dev_res, &mut dev_ok)] {
            match res {
                ResolveAttempt::ResolvedSelf | ResolveAttempt::ResolvedVirtual(None) => {
                    *ok_slot = true;
                    credited_any = true;
                }
                ResolveAttempt::ResolvedVirtual(Some(i)) | ResolveAttempt::ResolvedDep(i) => {
                    state.used_deps[i] = true;
                    *ok_slot = true;
                    credited_any = true;
                }
                ResolveAttempt::BoundaryError(err) => boundary_or_hard.push(err.to_string()),
                ResolveAttempt::HardError(msg) => boundary_or_hard.push(msg),
                ResolveAttempt::Unresolved => {}
            }
        }
        if prod_ok && dev_ok {
            return;
        }
        if !boundary_or_hard.is_empty() {
            for msg in boundary_or_hard {
                state.errors.push(format!(
                    "{}: automatic JSX (`jsxImportSource = \"{source}\"`) failed to resolve JSX runtime: {msg}",
                    self.label
                ));
            }
            return;
        }
        if !credited_any {
            match self.try_resolve_specifier(source, None, ResolveMode::JsTs) {
                ResolveAttempt::ResolvedSelf | ResolveAttempt::ResolvedVirtual(None) => return,
                ResolveAttempt::ResolvedVirtual(Some(i)) | ResolveAttempt::ResolvedDep(i) => {
                    state.used_deps[i] = true;
                    return;
                }
                ResolveAttempt::BoundaryError(err) => {
                    state.errors.push(format!(
                        "{}: automatic JSX (`jsxImportSource = \"{source}\"`) blocked: {err}",
                        self.label
                    ));
                    return;
                }
                ResolveAttempt::HardError(msg) => {
                    state.errors.push(format!(
                        "{}: automatic JSX (`jsxImportSource = \"{source}\"`) failed: {msg}",
                        self.label
                    ));
                    return;
                }
                ResolveAttempt::Unresolved => {}
            }
        }
        state.errors.push(format!(
            "{}: automatic JSX (`jsx = \"{}\"`, `jsxImportSource = \"{source}\"`) requires `{prod_spec}` and `{dev_spec}` (or `{source}`) in direct `deps`",
            self.label,
            self.jsx.as_deref().unwrap_or("react-jsx"),
        ));
    }

    fn check_unused_and_keep_deps(&self, state: &mut CheckState) {
        for (idx, dep) in self.deps.iter().enumerate() {
            let in_keep = self.keep_deps.contains(dep.label.as_str());
            if state.used_deps[idx] {
                if in_keep {
                    state.errors.push(format!(
                        "{}: stale `keep_deps` entry '{}' is already referenced by direct imports; remove it from `keep_deps`",
                        self.label, dep.label
                    ));
                }
                continue;
            }
            if in_keep || dep.is_ambient_dts || dep.is_harness_or_runtime {
                continue;
            }
            let kind = if dep.is_virtual_contract_only {
                "virtual-module contract dependency"
            } else {
                "direct dependency"
            };
            state.errors.push(format!(
                "{}: unused {kind} '{}' in `deps`; remove it from `deps` or add it to `keep_deps` if intentionally retained",
                self.label, dep.label
            ));
        }
    }
}

fn compile_dep(dep: &DirectDepSpec) -> Result<CompiledDep> {
    let exports = if dep.exports.is_empty() {
        None
    } else {
        Some(PackageExports::new(
            &dep.label,
            dep.module_name.clone(),
            dep.exports.clone(),
        )?)
    };
    let scope = TargetScope::new(
        &dep.label,
        dep.owned_files.iter().cloned(),
        dep.owned_dirs.iter().cloned(),
        ModuleMappings::new(&dep.module_mappings),
        dep.bare_modules.iter().cloned(),
        exports,
    );
    let mut prefixes: Vec<String> = dep
        .virtual_module_prefixes
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect();
    prefixes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let node_module_name = if dep.is_node_module {
        let name = dep
            .module_name
            .as_deref()
            .filter(|m| !m.is_empty())
            .ok_or_else(|| anyhow!("{}: `is_node_module` dep missing `module_name`", dep.label))?;
        Some(name.to_string())
    } else {
        None
    };
    let is_virtual_contract_only = (!dep.virtual_modules.is_empty() || !prefixes.is_empty())
        && dep.owned_files.is_empty()
        && dep.owned_dirs.is_empty()
        && dep.bare_modules.is_empty()
        && dep.exports.is_empty()
        && dep.module_mappings.is_empty()
        && node_module_name.is_none();
    Ok(CompiledDep {
        label: dep.label.clone(),
        scope,
        virtual_modules: dep
            .virtual_modules
            .iter()
            .filter(|m| !m.is_empty())
            .cloned()
            .collect(),
        virtual_module_prefixes: prefixes,
        is_ambient_dts: dep.is_ambient_dts,
        is_harness_or_runtime: dep.is_harness_or_runtime,
        node_module_name,
        is_virtual_contract_only,
    })
}
