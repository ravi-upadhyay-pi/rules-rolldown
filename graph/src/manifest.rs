//! JSON contracts written by the build rules and read by the runner and type checker.

use crate::output::{CodeSplitting, Filenames, Minify, Sourcemap};
use crate::tsconfig::{CheckOptions, EmitOptions};
use anyhow::{Context, Error, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Passing validation marker emitted by `check` and `typecheck`.
pub const VALIDATION_PASSED: &str = r#"{"version": 1, "data": {"status": "success"}}"#;

/// First-party sources that are imported together.
///
/// `srcs` and `exports` use logical paths, which are the same whether a file is checked in,
/// generated, or compiled ahead of time.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Library {
    /// Unique target label.
    pub id: String,
    /// Bare import name such as `@app/ui`; empty when only relative imports are used.
    pub name: String,
    /// Logical path to file on disk.
    pub srcs: BTreeMap<String, PathBuf>,
    /// Public subpath (`.` or `./badge`) to logical path; `None` makes every source public.
    pub exports: Option<BTreeMap<String, String>>,
    /// Import name to library or package id. Unnamed libraries are keyed by their id.
    pub deps: BTreeMap<String, String>,
    /// Import name to id of packages that only provide types, such as `@types/react`.
    pub types: BTreeMap<String, String>,
    pub define: BTreeMap<String, String>,
    pub tsconfig: EmitOptions,
    /// File extension to loader name, overriding [`Loader::for_path`].
    pub module_types: BTreeMap<String, Loader>,
    /// Logical paths that run on import. `None` lets Rolldown analyze each module.
    pub side_effects: Option<Vec<String>>,
    pub platforms: Vec<Platform>,
    pub plugins: Vec<PluginUse>,
    /// Specifiers this library expects the bundle's plugins to provide.
    pub bundle_imports: Vec<String>,
    /// Direct deps exempt from the unused-dependency check.
    pub keep_deps: Vec<String>,
    /// Directory written by `compile`; `None` compiles `srcs` in memory.
    pub compiled: Option<PathBuf>,
}

/// An unpacked npm package, whose own `package.json` decides what it exports.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpmPackage {
    /// Unique target label.
    pub id: String,
    /// Import name, which is also how the package refers to itself.
    pub name: String,
    /// Directory containing `package.json`.
    pub directory: PathBuf,
    /// Import name to package id.
    pub deps: BTreeMap<String, String>,
    /// Public subpath to file in `directory`, taking precedence over `package.json`.
    #[serde(default)]
    pub exports: BTreeMap<String, String>,
}

/// A plugin attached to a library or bundle.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginUse {
    pub name: String,
    #[serde(default)]
    pub options: Map<String, Value>,
    pub modes: Vec<Mode>,
    /// Modules only this plugin may provide, or prefixes of their names when ending in `*`.
    #[serde(default)]
    pub virtual_modules: Vec<String>,
    /// Command that runs Node.js; absent for built-in plugins.
    #[serde(default)]
    pub node: Vec<PathBuf>,
    /// Name to the command of a program the plugin runs, or to a single file.
    #[serde(default)]
    pub tools: BTreeMap<String, Tool>,
    /// Files and directories among `options`, which the dev server watches.
    #[serde(default)]
    pub inputs: Vec<PathBuf>,
    /// Whether the library may lack files for the plugin.
    #[serde(default)]
    pub may_match_nothing: bool,
}

/// How the build describes a program: a command, or the path of a file.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Tool {
    Command(Vec<PathBuf>),
    File(PathBuf),
}

/// Whether any declared virtual module pattern (exact, or ending in `*`) matches `specifier`.
pub fn matches_virtual(patterns: &[String], specifier: &str) -> bool {
    patterns.iter().any(|claim| match claim.strip_suffix('*') {
        Some(prefix) => specifier.starts_with(prefix),
        None => claim == specifier,
    })
}

/// Returns why a `virtual_modules` or `bundle_imports` pattern list is invalid, or `None`.
pub fn virtual_patterns_error(field: &str, patterns: &[String]) -> Option<String> {
    for pattern in patterns {
        let prefix = pattern.strip_suffix('*').unwrap_or(pattern);
        if pattern.is_empty() || pattern == "*" || prefix.contains('*') {
            return Some(format!(
                "`{field}` must be names, or prefixes followed by one `*`, got `{pattern}`"
            ));
        }
        let is_path = pattern.starts_with('/')
            || matches!(prefix, "." | "..")
            || pattern.starts_with("./")
            || pattern.starts_with("../")
            || prefix.contains("/../")
            || prefix.ends_with("/..");
        if is_path {
            return Some(format!("`{field}` cannot contain filesystem paths, got `{pattern}`"));
        }
    }
    None
}

impl PluginUse {
    /// Whether the plugin may provide the module `specifier`.
    pub fn claims(&self, specifier: &str) -> bool {
        matches_virtual(&self.virtual_modules, specifier)
    }
}

/// Everything needed to link one bundle, test, or dev build.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bundle {
    pub label: String,
    /// Output name to the module it starts from.
    pub entries: BTreeMap<String, Entry>,
    /// Every library in the link, dependencies first.
    pub libraries: Vec<Library>,
    pub packages: Vec<NpmPackage>,
    pub platform: Platform,
    pub mode: Mode,
    pub format: Format,
    /// Browser or ECMAScript target such as `es2020`; empty keeps modern syntax.
    pub target: String,
    pub define: BTreeMap<String, String>,
    pub plugins: Vec<PluginUse>,
    pub minify: Minify,
    /// Keeps the `name` of functions and classes.
    pub keep_names: bool,
    /// Removes exports of entries that nothing in the bundle uses.
    pub drop_entry_exports: bool,
    pub sourcemap: Option<Sourcemap>,
    pub single_file: bool,
    pub code_splitting: Option<CodeSplitting>,
    pub filenames: Filenames,
    /// Copies files named by `new URL("…", import.meta.url)`.
    pub url_assets: bool,
    /// Skips parts of side-effect-free modules that only export from others.
    pub lazy_barrel: bool,
    pub fail_on_warnings: bool,
    /// Writes an empty stylesheet for entries without styles.
    pub stable_stylesheets: bool,
    /// Leaves out all stylesheets. Modules still have the class names of `.module.css` files.
    pub omit_css: bool,
    /// Keeps the exact import order across chunks, at the cost of larger output.
    pub strict_execution_order: bool,
    /// Output path to a file or directory on disk, copied unchanged.
    pub static_files: BTreeMap<String, PathBuf>,
    /// Pre-structured static asset directories merged at the output root.
    pub static_dirs: Vec<PathBuf>,
    /// Libraries whose private files the entries may import.
    pub associates: Vec<String>,
    /// Keeps `node:` imports external on the browser platform, for tests running in Node.
    pub allow_node_builtins: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub library: String,
    /// Logical path; `None` selects the library's `.` export.
    pub path: Option<String>,
}

/// One library plus the public surface of its direct dependencies, without file locations.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSpec {
    pub library: Library,
    /// Libraries whose private files the checked library may import, for tests.
    #[serde(default)]
    pub associates: Vec<String>,
    /// Whether browser code may import `node:` modules, for tests running in Node.
    #[serde(default)]
    pub allow_node_builtins: bool,
    pub libraries: Vec<Library>,
    pub packages: Vec<NpmPackage>,
    /// Optional precompiled directories so `check` can reuse recorded imports without recompiling.
    #[serde(default)]
    pub compiled_dev: Option<PathBuf>,
    #[serde(default)]
    pub compiled_prod: Option<PathBuf>,
}

/// One library to type-check, with everything its types can refer to.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypecheckSpec {
    /// Id of the library to check, which is also in `libraries`.
    pub library: String,
    pub libraries: Vec<Library>,
    pub packages: Vec<NpmPackage>,
    /// Libraries whose private files the checked library may import, for tests.
    pub associates: Vec<String>,
    pub options: CheckOptions,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    #[default]
    Browser,
    Node,
    /// Any JavaScript runtime, without the globals and modules of browsers or Node.
    Neutral,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Development,
    #[default]
    Production,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Development, Mode::Production];

    /// Value of `process.env.NODE_ENV` and the matching package `exports` condition.
    pub fn node_env(self) -> &'static str {
        match self {
            Mode::Development => "development",
            Mode::Production => "production",
        }
    }
}

impl FromStr for Mode {
    type Err = Error;

    fn from_str(name: &str) -> Result<Mode> {
        let mode = Mode::ALL.into_iter().find(|mode| mode.node_env() == name);
        mode.with_context(|| format!("expected `development` or `production`, got `{name}`"))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Esm,
    Cjs,
    Iife,
}

/// How a file becomes a module.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    Code,
    Css,
    Json,
    Text,
    DataUrl,
    /// Copies the file into the output and exports its URL.
    Url,
}

impl Loader {
    pub fn for_path(path: &str) -> Loader {
        match extension(path) {
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "" => Loader::Code,
            "css" => Loader::Css,
            "json" => Loader::Json,
            "txt" | "md" => Loader::Text,
            _ => Loader::Url,
        }
    }
}

impl Library {
    pub fn loader(&self, path: &str) -> Loader {
        let suffix = format!(".{}", extension(path));
        self.module_types.get(&suffix).copied().unwrap_or_else(|| Loader::for_path(path))
    }

    /// Public subpath to logical path. Without `exports`, a library's only module is its `.`.
    pub fn public_modules(&self) -> BTreeMap<&str, &str> {
        if let Some(exports) = &self.exports {
            return exports
                .iter()
                .map(|(subpath, path)| (subpath.as_str(), path.as_str()))
                .collect();
        }
        let mut modules = self.srcs.keys().filter(|path| !is_declaration(path));
        match (modules.next(), modules.next()) {
            (Some(only), None) => BTreeMap::from([(".", only.as_str())]),
            _ => BTreeMap::new(),
        }
    }

    /// Whether another library may import `path` directly.
    pub fn is_public(&self, path: &str) -> bool {
        self.exports
            .as_ref()
            .is_none_or(|exports| exports.values().any(|exported| exported == path))
    }
}

pub fn extension(path: &str) -> &str {
    Path::new(path).extension().and_then(|extension| extension.to_str()).unwrap_or_default()
}

/// `.d.ts` files carry types only and never become modules.
pub fn is_declaration(path: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"].iter().any(|suffix| path.ends_with(suffix))
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn write_file(path: &Path, content: impl AsRef<[u8]>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_str_node_env_returns_mode() {
        // Arrange: the name of every mode.
        let names = Mode::ALL.map(Mode::node_env);

        // Act: parse each name.
        let modes = names.map(|name| name.parse::<Mode>().unwrap());

        // Assert: each names its own mode.
        assert_eq!(modes, Mode::ALL);
    }

    #[test]
    fn from_str_unknown_name_fails() {
        // Arrange: a name with the wrong case.
        let name = "Production";

        // Act: parse it.
        let error = name.parse::<Mode>().unwrap_err();

        // Assert: the message shows it and the choices.
        assert_eq!(error.to_string(), "expected `development` or `production`, got `Production`");
    }
}
