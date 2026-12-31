//! Reads `pnpm-lock.yaml` and `package-lock.json`.

use crate::packages::{Names, Package, Packages, registry_url};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Reads a lockfile, choosing the format from its file name.
pub fn read(path: &Path) -> Result<Packages> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    match path.file_name().and_then(|name| name.to_str()) {
        Some("pnpm-lock.yaml") => parse_pnpm(&text),
        Some("package-lock.json" | "npm-shrinkwrap.json") => parse_npm(&text),
        _ => bail!("expected pnpm-lock.yaml or package-lock.json"),
    }
    .with_context(|| format!("parsing {}", path.display()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PnpmLock {
    lockfile_version: String,
    #[serde(default)]
    importers: BTreeMap<String, PnpmImporter>,
    #[serde(default)]
    packages: BTreeMap<String, PnpmPackage>,
    #[serde(default)]
    snapshots: BTreeMap<String, PnpmSnapshot>,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[derive(Default)]
struct PnpmImporter {
    dependencies: BTreeMap<String, PnpmVersion>,
    dev_dependencies: BTreeMap<String, PnpmVersion>,
    optional_dependencies: BTreeMap<String, PnpmVersion>,
}

#[derive(Deserialize)]
struct PnpmVersion {
    version: String,
}

#[derive(Deserialize)]
struct PnpmPackage {
    resolution: PnpmResolution,
    #[serde(default)]
    os: Vec<String>,
    #[serde(default)]
    cpu: Vec<String>,
}

#[derive(Deserialize)]
struct PnpmResolution {
    integrity: Option<String>,
    tarball: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PnpmSnapshot {
    dependencies: Names,
    optional_dependencies: Names,
}

fn parse_pnpm(text: &str) -> Result<Packages> {
    let lock: PnpmLock = serde_yaml_ng::from_str(text)?;
    ensure!(
        lock.lockfile_version.starts_with("9."),
        "lockfile version {} is not supported; run `pnpm install` with pnpm 9 or newer",
        lock.lockfile_version
    );
    let mut keys = Keys::default();
    for snapshot in lock.snapshots.keys() {
        keys.add(without_peers(snapshot), snapshot);
    }
    let mut result = Packages::default();
    let importers = lock.importers.values().flat_map(|importer| {
        let regular = importer.dependencies.iter().chain(&importer.dev_dependencies);
        regular.chain(&importer.optional_dependencies)
    });
    for (name, PnpmVersion { version }) in importers {
        if let Some(key) = pnpm_reference(name, version).and_then(|snapshot| keys.get(&snapshot)) {
            add_direct(&mut result.direct, name, key);
        }
    }
    for (snapshot, links) in &lock.snapshots {
        let base = without_peers(snapshot);
        let package = lock.packages.get(base);
        let package = package.with_context(|| format!("no package entry for {snapshot}"))?;
        let mut deps = Names::new();
        for (name, version) in links.dependencies.iter().chain(&links.optional_dependencies) {
            let Some(target) = pnpm_reference(name, version) else {
                continue;
            };
            let is_native = lock
                .packages
                .get(without_peers(&target))
                .is_some_and(|package| !package.os.is_empty() || !package.cpu.is_empty());
            if links.optional_dependencies.contains_key(name) && is_native {
                continue;
            }
            let key = keys.get(&target).with_context(|| format!("no snapshot for {target}"))?;
            deps.insert(name.clone(), key);
        }
        let (name, version) = split_version(base)?;
        let url = package.resolution.tarball.clone();
        let package = Package {
            name: name.to_string(),
            version: version.to_string(),
            integrity: require_integrity(base, &package.resolution.integrity)?,
            sha256: None,
            size_bytes: None,
            url: url.unwrap_or_else(|| registry_url(name, version)),
            deps,
            peers: Names::new(),
        };
        result.packages.insert(keys.by_location[snapshot].clone(), package);
    }
    Ok(result)
}

/// `react-dom@19.0.0(react@19.0.0)` without the peers that distinguish copies of a package.
fn without_peers(snapshot: &str) -> &str {
    snapshot.split('(').next().unwrap_or(snapshot)
}

/// The snapshot key behind a dependency version, or `None` for workspace links.
fn pnpm_reference(name: &str, version: &str) -> Option<String> {
    if version.starts_with("link:") {
        return None;
    }
    let base = without_peers(version);
    // Aliases such as `string-width-cjs: string-width@4.2.3` name the real package.
    let is_alias = base.rfind('@').is_some_and(|at| at > 0) && !base.starts_with("file:");
    Some(if is_alias { version.to_string() } else { format!("{name}@{version}") })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NpmLock {
    lockfile_version: u32,
    #[serde(default)]
    packages: BTreeMap<String, NpmPackage>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct NpmPackage {
    name: Option<String>,
    version: String,
    resolved: Option<String>,
    integrity: Option<String>,
    link: bool,
    os: Vec<String>,
    cpu: Vec<String>,
    dependencies: Names,
    dev_dependencies: Names,
    optional_dependencies: Names,
    peer_dependencies: Names,
}

const NODE_MODULES: &str = "node_modules/";

fn parse_npm(text: &str) -> Result<Packages> {
    let lock: NpmLock = serde_json::from_str(text)?;
    ensure!(lock.lockfile_version >= 2, "lockfile version 1 is not supported; use npm 7 or newer");
    let mut keys = Keys::default();
    for (location, package) in &lock.packages {
        if location.contains(NODE_MODULES) && !package.link && !is_native(package) {
            keys.add(&format!("{}@{}", npm_name(location, package), package.version), location);
        }
    }
    let mut result = Packages::default();
    for (location, package) in &lock.packages {
        let find = |name: &String| {
            npm_lookup(&lock, location, name).and_then(|location| keys.get(&location))
        };
        if !location.contains(NODE_MODULES) {
            let direct = package.dependencies.keys().chain(package.dev_dependencies.keys());
            for name in direct.chain(package.optional_dependencies.keys()) {
                if let Some(key) = find(name) {
                    add_direct(&mut result.direct, name, key);
                }
            }
            continue;
        }
        let Some(key) = keys.get(location) else {
            continue;
        };
        let mut deps = Names::new();
        let names = package.dependencies.keys().chain(package.optional_dependencies.keys());
        for name in names.chain(package.peer_dependencies.keys()) {
            match find(name) {
                Some(key) => {
                    deps.insert(name.clone(), key);
                }
                None => ensure!(
                    !package.dependencies.contains_key(name),
                    "{location}: dependency `{name}` is missing"
                ),
            }
        }
        let name = npm_name(location, package);
        let url = package.resolved.clone();
        let package = Package {
            version: package.version.clone(),
            integrity: require_integrity(location, &package.integrity)?,
            sha256: None,
            size_bytes: None,
            url: url.unwrap_or_else(|| registry_url(&name, &package.version)),
            name,
            deps,
            peers: Names::new(),
        };
        result.packages.insert(key, package);
    }
    Ok(result)
}

fn is_native(package: &NpmPackage) -> bool {
    !package.os.is_empty() || !package.cpu.is_empty()
}

fn npm_name(location: &str, package: &NpmPackage) -> String {
    let installed = location.rsplit(NODE_MODULES).next().unwrap_or(location);
    package.name.clone().unwrap_or_else(|| installed.to_string())
}

/// Node's lookup: the nearest `node_modules/<name>` going up from `location`.
fn npm_lookup(lock: &NpmLock, location: &str, name: &str) -> Option<String> {
    let mut directory = location;
    loop {
        let prefix = if directory.is_empty() { String::new() } else { format!("{directory}/") };
        let candidate = format!("{prefix}{NODE_MODULES}{name}");
        if lock.packages.contains_key(&candidate) {
            return Some(candidate);
        }
        if directory.is_empty() {
            return None;
        }
        directory = directory.rfind('/').map_or("", |slash| &directory[..slash]);
    }
}

/// The first importer wins, so the root package decides what `//react` means.
fn add_direct(direct: &mut Names, name: &str, key: String) {
    let chosen = direct.entry(name.to_string()).or_insert_with(|| key.clone());
    if *chosen != key {
        eprintln!("note: `{name}` is {chosen}; another workspace package uses {key}");
    }
}

/// Assigns `name@version` to the first copy of a package and adds a hash of the location to others.
#[derive(Default)]
struct Keys {
    used: BTreeSet<String>,
    by_location: BTreeMap<String, String>,
}

impl Keys {
    fn add(&mut self, base: &str, location: &str) {
        let mut key = base.replace(':', "_");
        if !self.used.insert(key.clone()) {
            let hash = BASE64_URL_SAFE_NO_PAD.encode(&Sha256::digest(location)[..6]);
            key = format!("{key}_{hash}");
        }
        self.by_location.insert(location.to_string(), key);
    }

    fn get(&self, location: &str) -> Option<String> {
        self.by_location.get(location).cloned()
    }
}

fn split_version(base: &str) -> Result<(&str, &str)> {
    let at = base[1..].find('@').with_context(|| format!("no version in {base}"))? + 1;
    Ok((&base[..at], &base[at + 1..]))
}

fn require_integrity(package: &str, integrity: &Option<String>) -> Result<String> {
    let integrity = integrity.clone();
    integrity.with_context(|| {
        format!("{package} has no integrity hash; use a registry version or tarball")
    })
}
