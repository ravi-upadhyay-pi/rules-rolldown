//! Reads package metadata from an npm registry or a directory of saved metadata.

use crate::packages::Names;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Metadata for all versions of one package.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Metadata {
    pub dist_tags: Names,
    pub versions: BTreeMap<String, Version>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Version {
    pub dependencies: Names,
    pub optional_dependencies: Names,
    pub peer_dependencies: Names,
    pub peer_dependencies_meta: BTreeMap<String, PeerMeta>,
    /// Non-empty for packages holding native binaries.
    pub os: BTreeSet<String>,
    pub cpu: BTreeSet<String>,
    pub dist: Dist,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PeerMeta {
    pub optional: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Dist {
    pub tarball: String,
    pub integrity: Option<String>,
}

#[derive(Debug)]
pub enum Registry {
    Http(String),
    /// `<directory>/<name>.json` files whose tarball paths are relative to the directory.
    Directory(PathBuf),
}

impl Registry {
    pub fn new(location: &str) -> Registry {
        match location.starts_with("http://") || location.starts_with("https://") {
            true => Registry::Http(location.trim_end_matches('/').to_string()),
            false => Registry::Directory(PathBuf::from(location)),
        }
    }

    pub fn metadata(&self, name: &str) -> Result<Metadata> {
        let text = match self {
            Registry::Http(url) => download(&format!("{url}/{}", name.replace('/', "%2f"))),
            Registry::Directory(directory) => {
                fs::read_to_string(directory.join(format!("{name}.json"))).map_err(Into::into)
            }
        };
        let text = text.with_context(|| format!("looking up {name}"))?;
        serde_json::from_str(&text).with_context(|| format!("parsing metadata of {name}"))
    }
}

/// Uses `curl`, which already honors the machine's proxy and certificate setup.
fn download(url: &str) -> Result<String> {
    let output = Command::new("curl")
        .args(["-fsSL", "-H", "Accept: application/vnd.npm.install-v1+json", url])
        .output()
        .context("running curl")?;
    ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(String::from_utf8(output.stdout)?)
}
