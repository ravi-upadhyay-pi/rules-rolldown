// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::scope_jsx_plugin::ScopeJsxConfig;
pub use crate::workspace_plugin::{
    DirectPrebundledDep, FileEntry, FileOrigin, ScopedWorkspaceSpec, WorkspacePluginConfig,
};
use anyhow::{Context, Result};
use oxc_resolve::strip_known_ext;
pub use rules_rolldown_plugin::PluginSpec as PluginInstanceSpec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ScopeSpec {
    pub label: String,
    #[serde(default)]
    pub package_name: String,
    #[serde(default)]
    pub entry: String,
    #[serde(default)]
    pub prebundled: bool,
    #[serde(default)]
    pub module_name: Option<String>,
    #[serde(default)]
    pub exports: BTreeMap<String, String>,
    #[serde(default)]
    pub prebundle_dirs: Vec<String>,
    #[serde(default)]
    pub prebundle_files: Vec<String>,
    #[serde(default)]
    pub srcs: Vec<String>,
    #[serde(default)]
    pub assets: Vec<String>,
    #[serde(default)]
    pub direct_deps: Option<Vec<String>>,
    #[serde(default)]
    pub plugins: Vec<PluginInstanceSpec>,
    #[serde(default)]
    pub plugin_inputs: Vec<String>,
    #[serde(default)]
    pub module_types: BTreeMap<String, String>,
    #[serde(default)]
    pub define: BTreeMap<String, String>,
    #[serde(default)]
    pub jsx: String,
    #[serde(default)]
    pub jsx_import_source: String,
    #[serde(default)]
    pub jsx_factory: String,
    #[serde(default)]
    pub jsx_fragment_factory: String,
}

impl ScopeSpec {
    pub fn jsx_config(&self) -> ScopeJsxConfig {
        ScopeJsxConfig {
            jsx: self.jsx.clone(),
            jsx_import_source: self.jsx_import_source.clone(),
            jsx_factory: self.jsx_factory.clone(),
            jsx_fragment_factory: self.jsx_fragment_factory.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OxcManifest {
    pub label: String,
    #[serde(default)]
    pub workspace_name: String,
    #[serde(default)]
    pub package_name: String,
    #[serde(default)]
    pub entry: String,
    /// Multi-entry map (`entry_name -> workspace_short_path`).
    #[serde(default)]
    pub entries: BTreeMap<String, String>,
    /// Export map (`"."` / `"./sub"` -> `workspace_short_path`) used by prebundling
    /// to derive deterministic package-relative entry stems (`a/index.mjs`, `b/index.mjs`).
    #[serde(default)]
    pub exports: BTreeMap<String, String>,
    /// Target runtime platform (`""` / `"browser"` or `"node"`).
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub define: BTreeMap<String, String>,
    #[serde(default)]
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub dirs: Vec<FileEntry>,
    #[serde(default)]
    pub static_files: BTreeMap<String, String>,
    /// Declared root `rolldown_lib` labels enforced by `WorkspacePlugin`.
    #[serde(default)]
    pub root_libs: Vec<String>,
    /// Bundle-owned non-code `assets` short paths allowed from bundle roots.
    #[serde(default)]
    pub bundle_assets: Vec<String>,
    /// Opaque static passthrough `data` short paths refused as JS/ESM/CSS module imports.
    #[serde(default)]
    pub bundle_data_files: Vec<String>,
    /// Bundle-level plugin input short paths allowed from bundle roots.
    #[serde(default)]
    pub plugin_inputs: Vec<String>,
    #[serde(default)]
    pub plugin_tools: BTreeMap<String, FileEntry>,
    #[serde(default)]
    pub module_mappings: BTreeMap<String, String>,
    #[serde(default)]
    pub dts_modules: Vec<String>,
    #[serde(default)]
    pub extensions: BTreeMap<String, Value>,
    #[serde(default)]
    pub bundle_plugins: Vec<PluginInstanceSpec>,
    #[serde(default)]
    pub scopes: Vec<ScopeSpec>,
    #[serde(default)]
    pub direct_prebundled_deps: Vec<DirectPrebundledDep>,
}

impl OxcManifest {
    pub fn from_file(path: &Path) -> Result<Self> {
        serde_json::from_str(
            &fs::read_to_string(path)
                .with_context(|| format!("failed to read Rolldown manifest {}", path.display()))?,
        )
        .with_context(|| format!("failed to parse Rolldown manifest {}", path.display()))
    }

    pub fn is_node_platform(&self) -> bool {
        self.platform == "node"
    }

    pub fn to_workspace_config(
        &self,
        dev_mode: bool,
        external_deps: bool,
    ) -> WorkspacePluginConfig {
        WorkspacePluginConfig {
            label: self.label.clone(),
            workspace_name: self.workspace_name.clone(),
            package_name: self.package_name.clone(),
            files: self.files.clone(),
            dirs: self.dirs.clone(),
            plugin_tools: self.plugin_tools.clone(),
            manifest_path: None,
            module_mappings: self.module_mappings.clone(),
            dts_modules: self.dts_modules.clone(),
            dev_mode,
            external_deps,
            dir_output: false,
            build_mode: String::new(),
            root_libs: self.root_libs.clone(),
            bundle_assets: self.bundle_assets.clone(),
            bundle_data_files: self.bundle_data_files.clone(),
            plugin_inputs: self.plugin_inputs.clone(),
            scopes: self
                .scopes
                .iter()
                .map(|s| ScopedWorkspaceSpec {
                    label: s.label.clone(),
                    package_name: s.package_name.clone(),
                    entry: s.entry.clone(),
                    prebundled: s.prebundled,
                    module_name: s.module_name.clone(),
                    exports: s.exports.clone(),
                    prebundle_dirs: s.prebundle_dirs.clone(),
                    prebundle_files: s.prebundle_files.clone(),
                    srcs: s.srcs.clone(),
                    assets: s.assets.clone(),
                    direct_deps: s.direct_deps.clone(),
                    module_types: s.module_types.clone(),
                })
                .collect(),
        }
    }
}

/// Computes the deterministic package-relative entry stem inside `<name>_prebundle/` for an
/// exported code file (e.g. `("pkg/a/index.ts", "pkg")` -> `"a/index"` -> `"a/index.mjs"`).
pub fn prebundle_entry_stem(short_path: &str, package_name: &str) -> String {
    let clean = short_path.trim_start_matches("./").trim_start_matches('/');
    let pkg = package_name.trim_matches('/');
    let rel = if !pkg.is_empty() {
        clean
            .strip_prefix(pkg)
            .and_then(|s| s.strip_prefix('/'))
            .unwrap_or(clean)
    } else {
        clean
    };
    strip_known_ext(rel).to_string()
}

pub fn file_rel_path(short_path: &str, package_name: &str, workspace_name: &str) -> String {
    if let Some(ext) = short_path.strip_prefix("../") {
        return format!("external/{ext}");
    }
    if package_name.is_empty() {
        return short_path.to_string();
    }
    if let Some(rel) = short_path
        .strip_prefix(package_name)
        .and_then(|s| s.strip_prefix('/'))
    {
        return rel.to_string();
    }
    if workspace_name.is_empty() {
        short_path.to_string()
    } else {
        format!("{workspace_name}/{short_path}")
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    #[test]
    fn prebundle_entry_stem_packageLocalFile_stripsPackageAndExt() {
        assert_eq!(
            prebundle_entry_stem("examples/basic_app/ui/button.ts", "examples/basic_app"),
            "ui/button"
        );
    }

    #[test]
    fn file_rel_path_packageLocalFile_stripsPackagePrefix() {
        assert_eq!(
            file_rel_path("examples/app/sub/index.html", "examples/app", "my_ws"),
            "sub/index.html"
        );
    }

    #[test]
    fn file_rel_path_crossPackageFile_prefixesWithWorkspaceName() {
        assert_eq!(
            file_rel_path("examples/shared/index.html", "examples/app", "my_ws"),
            "my_ws/examples/shared/index.html"
        );
    }
}
