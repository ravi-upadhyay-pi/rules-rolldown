// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn default_platform() -> String {
    "browser".to_string()
}

/// JSON manifest consumed by `oxc-depcheck` (metadata-only, zero upstream file contents).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DepCheckManifest {
    /// Canonical target label being checked (e.g. `"//pkg:my_lib"`).
    pub label: String,
    /// Optional workspace prefix stripped for workspace-rooted imports (empty when disabled).
    #[serde(default)]
    pub workspace_name: String,
    /// Target runtime platform (`"browser"` or `"node"`). When `"node"`, Node.js built-in modules
    /// (`node:*` and bare built-in names) are permitted without a declared dep.
    #[serde(default = "default_platform")]
    pub platform: String,
    /// True for ambient `.d.ts` targets (forbids top-level `import`/`export` and string-named
    /// `declare module '...'`).
    #[serde(default)]
    pub is_ambient_dts: bool,
    /// Configured JSX mode on this target (`"react-jsx"`, `"react-jsxdev"`, `"react"`, `"preserve"`,
    /// or `"react-native"`), derived from target `tsconfig` or attached plugins.
    #[serde(default)]
    pub jsx: Option<String>,
    /// Configured `jsxImportSource` for automatic JSX modes (defaults to `"react"` when omitted).
    #[serde(default)]
    pub jsx_import_source: Option<String>,
    /// Direct source files (`srcs`); all `short_path`s belong to `self`, and JS/TS files are parsed.
    #[serde(default)]
    pub srcs: Vec<SourceFileEntry>,
    /// Direct non-code assets (`assets`); all `short_path`s belong to `self`, and `.css` assets are
    /// parsed for `@import` and `url(...)`.
    #[serde(default)]
    pub assets: Vec<SourceFileEntry>,
    /// Exact virtual modules declared by plugins attached directly on this target's `plugins` attr.
    #[serde(default)]
    pub attached_virtual_modules: Vec<String>,
    /// Virtual module prefixes declared by plugins attached directly on this target's `plugins` attr.
    #[serde(default)]
    pub attached_virtual_module_prefixes: Vec<String>,
    /// Direct dependencies (source libraries and virtual-module plugin contracts).
    #[serde(default)]
    pub deps: Vec<DirectDepSpec>,
    /// Direct dependency labels explicitly retained via `keep_deps`.
    #[serde(default)]
    pub keep_deps: Vec<String>,
}

/// Direct source or asset file entry belonging to the target under check.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SourceFileEntry {
    /// Canonical workspace-relative short path (e.g. `"pkg/sub/app.tsx"`).
    pub short_path: String,
    /// Action-relative filesystem path to read (may be empty for non-CSS assets).
    #[serde(default)]
    pub exec_path: String,
}

/// Metadata-only descriptor of one direct dependency.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DirectDepSpec {
    /// Canonical label of this direct dependency.
    pub label: String,
    /// Direct owned files (`short_path`s) belonging to this dep.
    #[serde(default)]
    pub owned_files: Vec<String>,
    /// Owned directory prefixes (`short_path`s) belonging to this dep.
    #[serde(default)]
    pub owned_dirs: Vec<String>,
    /// Prefix mappings (`mod_key -> workspace_root`) exposed by this dep.
    #[serde(default)]
    pub module_mappings: BTreeMap<String, String>,
    /// Exact bare module specifiers exposed by this dep.
    #[serde(default)]
    pub bare_modules: Vec<String>,
    /// Optional npm-style package name (`module_name`) paired with `exports`.
    #[serde(default)]
    pub module_name: Option<String>,
    /// Optional npm-style `exports` subpath map (`"." | "./subpath" -> canonical_short_path`).
    #[serde(default)]
    pub exports: BTreeMap<String, String>,
    /// Exact virtual modules declared by this direct virtual-module contract dep.
    #[serde(default)]
    pub virtual_modules: Vec<String>,
    /// Virtual module prefixes declared by this direct virtual-module contract dep.
    #[serde(default)]
    pub virtual_module_prefixes: Vec<String>,
    /// True if this dep is an ambient `.d.ts` target (exempt from unused-dep check).
    #[serde(default)]
    pub is_ambient_dts: bool,
    /// True if this dep is an implicit test harness or plugin runtime dep (exempt from unused-dep check).
    #[serde(default)]
    pub is_harness_or_runtime: bool,
    /// True if this dep wraps an opaque Node.js package (matches `module_name` and subpaths).
    #[serde(default)]
    pub is_node_module: bool,
}
