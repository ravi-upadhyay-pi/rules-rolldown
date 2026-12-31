//! Computes and caches what the build rules need to download and unpack tarballs.

use crate::packages::{Package, Packages};
use crate::tarball::{is_valid_strip_prefix, package_root};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;

/// What the build rules need to know about a tarball.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TarballDigest {
    pub sha256: String,
    pub size_bytes: u64,
    /// Directory that holds the package, or empty if it has none.
    pub strip_prefix: String,
}

/// Reads an existing packages JSON file as a digest cache, ignoring missing or corrupt files so
/// `lock` and `sync` can regenerate cleanly after merge conflicts or corruption.
pub fn read_existing(path: &Path) -> Option<Packages> {
    Packages::read(path).ok()
}

/// Records the digest of every package that lacks a valid one, reusing matching entries from
/// `existing` first, then fetching any remaining tarballs once per `(url, integrity)`.
pub fn populate(
    packages: &mut Packages,
    existing: Option<&Packages>,
    fetch: &dyn Fn(&str) -> Result<Vec<u8>>,
) -> Result<()> {
    if let Some(existing) = existing {
        reuse(packages, existing);
    }
    let mut known = recorded_digests(packages);
    for (key, package) in &mut packages.packages {
        if recorded_digest(package).is_some() {
            continue;
        }
        let source = source(package);
        if !known.contains_key(&source) {
            let bytes = fetch(&package.url).with_context(|| format!("downloading {key}"))?;
            let digest = compute(&bytes, &package.integrity)
                .with_context(|| format!("verifying {key} ({})", package.url))?;
            known.insert(source.clone(), digest);
        }
        record(package, &known[&source]);
    }
    Ok(())
}

/// Carries over valid digests from `existing` onto `packages` whenever a package's
/// `(url, integrity)` is unchanged, avoiding redundant downloads and keeping `--check` offline.
pub fn reuse(packages: &mut Packages, existing: &Packages) {
    let known = recorded_digests(existing);
    for package in packages.packages.values_mut() {
        if recorded_digest(package).is_none()
            && let Some(digest) = known.get(&source(package))
        {
            record(package, digest);
        }
    }
}

/// Valid digests in `packages` by [`source`].
fn recorded_digests(packages: &Packages) -> HashMap<(String, String), TarballDigest> {
    let packages = packages.packages.values();
    packages.filter_map(|package| Some((source(package), recorded_digest(package)?))).collect()
}

/// The digest of `package`, unless some of it is missing or malformed.
pub fn recorded_digest(package: &Package) -> Option<TarballDigest> {
    Some(TarballDigest {
        sha256: package.sha256.clone().filter(|hash| is_hex_sha256(hash))?,
        size_bytes: package.size_bytes?,
        strip_prefix: package
            .strip_prefix
            .clone()
            .filter(|prefix| is_valid_strip_prefix(prefix))?,
    })
}

fn record(package: &mut Package, digest: &TarballDigest) {
    let TarballDigest { sha256, size_bytes, strip_prefix } = digest.clone();
    package.sha256 = Some(sha256);
    package.size_bytes = Some(size_bytes);
    package.strip_prefix = Some(strip_prefix);
}

/// What identifies the content of a package's tarball.
fn source(package: &Package) -> (String, String) {
    (package.url.clone(), package.integrity.clone())
}

/// Validates serialized lockfile `current` against `packages` offline by reusing valid
/// digests from `current` and requiring every package to carry a valid digest.
pub fn check_lock(packages: &mut Packages, current: &str) -> Result<bool> {
    if let Ok(existing) = serde_json::from_str::<Packages>(current) {
        reuse(packages, &existing);
    }
    let complete = packages.packages.values().all(|package| recorded_digest(package).is_some());
    Ok(complete && current == packages.to_json()?)
}

/// Verifies `bytes` against its SRI `integrity` string and describes it.
pub fn compute(bytes: &[u8], integrity: &str) -> Result<TarballDigest> {
    verify_integrity(bytes, integrity)?;
    Ok(TarballDigest {
        sha256: hex_lower(&Sha256::digest(bytes)),
        size_bytes: bytes.len() as u64,
        strip_prefix: package_root(bytes)?,
    })
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Reads the tarball at `url`, whose `file:` paths are relative to `directory`.
pub fn fetch(directory: &Path, url: &str) -> Result<Vec<u8>> {
    let Some(file) = url.strip_prefix("file:") else {
        return download(url);
    };
    let path = directory.join(file);
    fs::read(&path).with_context(|| format!("reading {}", path.display()))
}

/// Uses `curl`, which already honors the machine's proxy and certificate setup.
fn download(url: &str) -> Result<Vec<u8>> {
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--connect-timeout",
            "30",
            "--max-time",
            "300",
            "--",
            url,
        ])
        .output()
        .context("running curl")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = stderr.trim();
        if message.is_empty() {
            bail!("curl failed ({})", output.status);
        }
        bail!("{message}");
    }
    Ok(output.stdout)
}

/// Whether `hash` is a 64-character lowercase hexadecimal SHA-256 digest.
fn is_hex_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Algorithm {
    Sha256,
    Sha384,
    Sha512,
}

impl Algorithm {
    fn parse(name: &str) -> Option<Algorithm> {
        if name.eq_ignore_ascii_case("sha512") {
            Some(Algorithm::Sha512)
        } else if name.eq_ignore_ascii_case("sha384") {
            Some(Algorithm::Sha384)
        } else if name.eq_ignore_ascii_case("sha256") {
            Some(Algorithm::Sha256)
        } else {
            None
        }
    }

    fn name(self) -> &'static str {
        match self {
            Algorithm::Sha256 => "sha256",
            Algorithm::Sha384 => "sha384",
            Algorithm::Sha512 => "sha512",
        }
    }

    fn digest(self, bytes: &[u8]) -> Vec<u8> {
        match self {
            Algorithm::Sha256 => Sha256::digest(bytes).to_vec(),
            Algorithm::Sha384 => Sha384::digest(bytes).to_vec(),
            Algorithm::Sha512 => Sha512::digest(bytes).to_vec(),
        }
    }
}

/// Verifies `bytes` per W3C SRI: keeps only entries of the strongest supported algorithm present
/// (`sha512` > `sha384` > `sha256`), strips optional `?options`, accepts padded or unpadded
/// standard base64, and succeeds iff any entry in that strongest group matches.
fn verify_integrity(bytes: &[u8], integrity: &str) -> Result<()> {
    let mut strongest: Option<Algorithm> = None;
    let mut candidates: Vec<(Algorithm, Option<Vec<u8>>)> = Vec::new();
    for token in integrity.split_whitespace() {
        let entry = token.split_once('?').map_or(token, |(head, _)| head);
        let Some((algorithm, encoded)) = entry.split_once('-') else {
            continue;
        };
        let Some(algorithm) = Algorithm::parse(algorithm) else {
            continue;
        };
        let decoded = BASE64_STANDARD
            .decode(encoded)
            .or_else(|_| BASE64_STANDARD_NO_PAD.decode(encoded))
            .ok();
        strongest = Some(strongest.map_or(algorithm, |current| current.max(algorithm)));
        candidates.push((algorithm, decoded));
    }
    let Some(algorithm) = strongest else {
        bail!("`{integrity}` has no sha256, sha384, or sha512 hash");
    };
    let actual = algorithm.digest(bytes);
    let matched = candidates
        .into_iter()
        .filter(|(candidate, _)| *candidate == algorithm)
        .any(|(_, expected)| expected.as_deref() == Some(actual.as_slice()));
    ensure!(
        matched,
        "integrity mismatch: expected {integrity}, got {}-{}",
        algorithm.name(),
        BASE64_STANDARD.encode(&actual)
    );
    Ok(())
}
