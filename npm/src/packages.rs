//! The package list shared by lockfile import, the store, and the build rules.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub type Names = BTreeMap<String, String>;

/// Every locked package by key, which is `name@version` plus a suffix for extra copies.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Packages {
    /// Import name to package key, for packages the repository uses itself.
    pub direct: Names,
    pub packages: BTreeMap<String, Package>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// Hashes published by the registry, checked when `sha256` is computed.
    pub integrity: String,
    /// Lowercase hex SHA-256 of the tarball, which Buck2 verifies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Compressed tarball size in bytes, enabling REAPI cache lookup without downloading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// Directory in the tarball that holds the package, or empty if it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strip_prefix: Option<String>,
    /// Tarball URL; `file:` paths are relative to the file holding this list.
    pub url: String,
    /// Import name to package key, including peer dependencies.
    pub deps: Names,
    /// Peer dependency ranges, kept so that `add` can point peers at a newer default version.
    #[serde(default, skip_serializing_if = "Names::is_empty")]
    pub peers: Names,
}

impl Packages {
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)? + "\n")
    }

    pub fn read(path: &Path) -> Result<Packages> {
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
    }

    /// Keys of everything `key` depends on, without `key` itself.
    pub fn transitive(&self, key: &str) -> Vec<&str> {
        let mut found: Vec<&str> = Vec::new();
        let mut pending: Vec<&str> = self.packages[key].deps.values().map(String::as_str).collect();
        while let Some(dep) = pending.pop() {
            if dep != key && !found.contains(&dep) {
                found.push(dep);
                pending.extend(self.packages[dep].deps.values().map(String::as_str));
            }
        }
        found.sort_unstable();
        found
    }
}

pub fn registry_url(name: &str, version: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or(name);
    format!("https://registry.npmjs.org/{name}/-/{file}-{version}.tgz")
}
