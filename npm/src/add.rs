//! Adds packages from a registry, reusing versions that are already present.

use crate::packages::{Names, Package, Packages};
use crate::registry::{Metadata, Registry};
use anyhow::{Context, Result, anyhow, bail};
use nodejs_semver::{Range, Version};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Adds each `name`, `name@version`, or `name@range`, and makes it the default version.
///
/// `locate` turns a tarball address from the registry into one that can be stored.
pub fn add(
    packages: &mut Packages,
    registry: &Registry,
    requests: &[String],
    locate: &dyn Fn(&str) -> Result<String>,
) -> Result<()> {
    let mut resolver =
        Resolver { packages, registry, locate, metadata: BTreeMap::new(), pending: Vec::new() };
    // Requested packages go first, so that peer dependencies find them.
    for request in requests {
        let (name, range) = split_request(request);
        let key = resolver.install(name, range)?;
        resolver.packages.direct.insert(name.to_string(), key);
    }
    while let Some((key, name)) = resolver.pending.pop() {
        resolver.link(&key, &name).with_context(|| key.clone())?;
    }
    point_peers_at_defaults(packages)
}

struct Resolver<'a> {
    packages: &'a mut Packages,
    registry: &'a Registry,
    locate: &'a dyn Fn(&str) -> Result<String>,
    metadata: BTreeMap<String, Rc<Metadata>>,
    /// Packages added without their dependencies so far, as `(key, name)`.
    pending: Vec<(String, String)>,
}

impl Resolver<'_> {
    fn metadata(&mut self, name: &str) -> Result<Rc<Metadata>> {
        if let Some(metadata) = self.metadata.get(name) {
            return Ok(Rc::clone(metadata));
        }
        let metadata = Rc::new(self.registry.metadata(name)?);
        self.metadata.insert(name.to_string(), Rc::clone(&metadata));
        Ok(metadata)
    }

    /// Adds the version npm would choose for `range` and returns its key.
    fn install(&mut self, name: &str, range: &str) -> Result<String> {
        let metadata = self.metadata(name)?;
        let version = choose(&metadata, range).with_context(|| format!("{name}@{range}"))?;
        let key = format!("{name}@{version}");
        if self.packages.packages.contains_key(&key) {
            return Ok(key);
        }
        let details = &metadata.versions[&version];
        let package = Package {
            name: name.to_string(),
            integrity: details
                .dist
                .integrity
                .clone()
                .with_context(|| format!("{key} has no integrity hash"))?,
            sha256: None,
            size_bytes: None,
            strip_prefix: None,
            url: (self.locate)(&details.dist.tarball)?,
            version,
            deps: Names::new(),
            peers: details.peer_dependencies.clone(),
        };
        self.packages.packages.insert(key.clone(), package);
        self.pending.push((key.clone(), name.to_string()));
        Ok(key)
    }

    /// Finds or installs every dependency of a newly added package.
    fn link(&mut self, key: &str, name: &str) -> Result<()> {
        let version = self.packages.packages[key].version.clone();
        let metadata = self.metadata(name)?;
        let details = &metadata.versions[&version];
        let is_optional = |peer: &String| {
            details.peer_dependencies_meta.get(peer).is_some_and(|meta| meta.optional)
        };
        let peers = details.peer_dependencies.iter().filter(|(peer, _)| !is_optional(peer));
        let wanted = details.dependencies.iter().chain(peers).chain(&details.optional_dependencies);
        for (import_name, range) in wanted {
            let (name, range) = split_alias(import_name, range)?;
            if details.optional_dependencies.contains_key(import_name)
                && self.is_native(&name, &range)?
            {
                continue;
            }
            let target = match self.packages.find(&name, &range)? {
                Some(key) => key,
                None => self.install(&name, &range)?,
            };
            self.packages
                .packages
                .get_mut(key)
                .context("package disappeared")?
                .deps
                .insert(import_name.clone(), target);
        }
        Ok(())
    }

    fn is_native(&mut self, name: &str, range: &str) -> Result<bool> {
        let metadata = self.metadata(name)?;
        let version = &metadata.versions[&choose(&metadata, range)?];
        Ok(!version.os.is_empty() || !version.cpu.is_empty())
    }
}

impl Packages {
    /// The default version of `name` if it matches, or else the newest one present that does.
    fn find(&self, name: &str, range: &str) -> Result<Option<String>> {
        let range = parse_range(range)?;
        let matches = |package: &Package| -> Option<Version> {
            let version = Version::parse(&package.version).ok()?;
            (package.name == name && range.satisfies(&version)).then_some(version)
        };
        if let Some(default) = self.direct.get(name)
            && matches(&self.packages[default]).is_some()
        {
            return Ok(Some(default.clone()));
        }
        let present = self.packages.iter();
        let newest = present
            .filter_map(|(key, package)| Some((matches(package)?, key)))
            .max_by(|(left, _), (right, _)| left.cmp(right));
        Ok(newest.map(|(_, key)| key.clone()))
    }
}

/// Lets packages share the default version of a peer such as `react` whenever their range allows.
fn point_peers_at_defaults(packages: &mut Packages) -> Result<()> {
    let mut links = Vec::new();
    for (key, package) in &packages.packages {
        for (peer, range) in &package.peers {
            if let Some(default) = packages.direct.get(peer)
                && packages.find(peer, range)?.as_ref() == Some(default)
            {
                links.push((key.clone(), peer.clone(), default.clone()));
            }
        }
    }
    for (key, peer, default) in links {
        if let Some(package) = packages.packages.get_mut(&key) {
            package.deps.insert(peer, default);
        }
    }
    Ok(())
}

/// A tag, or npm's choice for a range: `latest` if it matches, otherwise the newest match.
fn choose(metadata: &Metadata, range: &str) -> Result<String> {
    if let Some(version) = metadata.dist_tags.get(range) {
        return Ok(version.clone());
    }
    let range = parse_range(range)?;
    let matching = metadata.versions.keys().filter_map(|text| {
        let version = Version::parse(text).ok()?;
        range.satisfies(&version).then_some((version, text))
    });
    let matching: Vec<_> = matching.collect();
    let latest = metadata.dist_tags.get("latest");
    let latest = matching.iter().find(|(_, text)| Some(*text) == latest);
    let chosen = latest.or_else(|| matching.iter().max_by(|(left, _), (right, _)| left.cmp(right)));
    chosen.map(|(_, text)| text.to_string()).context("no published version matches")
}

fn parse_range(range: &str) -> Result<Range> {
    let range = if range.is_empty() { "*" } else { range };
    Range::parse(range).map_err(|error| anyhow!("`{range}` is not a version range: {error}"))
}

/// `@scope/name@^1` becomes `("@scope/name", "^1")`; the version defaults to `latest`.
fn split_request(request: &str) -> (&str, &str) {
    match request.char_indices().skip(1).find(|(_, character)| *character == '@') {
        Some((at, _)) => (&request[..at], &request[at + 1..]),
        None => (request, "latest"),
    }
}

/// Resolves `npm:other@range` to the package it names.
fn split_alias(import_name: &str, range: &str) -> Result<(String, String)> {
    if let Some(target) = range.strip_prefix("npm:") {
        let (name, range) = split_request(target);
        return Ok((name.to_string(), range.to_string()));
    }
    if range.contains(':') || range.contains('/') {
        bail!("`{import_name}` comes from `{range}`; only registry packages are supported");
    }
    Ok((import_name.to_string(), range.to_string()))
}
