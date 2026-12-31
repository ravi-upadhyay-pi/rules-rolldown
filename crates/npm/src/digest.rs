//! Computes and caches tarball SHA-256 hashes and byte sizes for Buck2's `download_file`.

use crate::packages::{Package, Packages};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

/// Content digest that Buck2 needs to look up or verify a remote tarball natively.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TarballDigest {
    pub sha256: String,
    pub size_bytes: u64,
}

/// Reads an existing packages JSON file as a digest cache, ignoring missing or corrupt files so
/// `lock` and `sync` can regenerate cleanly after merge conflicts or corruption.
pub fn read_existing(path: &Path) -> Option<Packages> {
    Packages::read(path).ok()
}

/// Fills missing or invalid `sha256` and `size_bytes` on HTTP packages by reusing matching entries
/// from `existing` first, then fetching any remaining tarballs once per `(url, integrity)`.
pub fn populate(
    packages: &mut Packages,
    existing: Option<&Packages>,
    fetch: &dyn Fn(&str) -> Result<Vec<u8>>,
) -> Result<()> {
    if let Some(existing) = existing {
        reuse(packages, existing);
    }
    let mut memo: HashMap<(String, String), TarballDigest> = packages
        .packages
        .values()
        .filter(|package| is_http(&package.url) && has_valid_digest(package))
        .map(|package| {
            (
                (package.url.clone(), package.integrity.clone()),
                TarballDigest {
                    sha256: package.sha256.clone().unwrap(),
                    size_bytes: package.size_bytes.unwrap(),
                },
            )
        })
        .collect();
    for (key, package) in &mut packages.packages {
        if !is_http(&package.url) || has_valid_digest(package) {
            continue;
        }
        let cache_key = (package.url.clone(), package.integrity.clone());
        let digest = match memo.get(&cache_key) {
            Some(digest) => digest.clone(),
            None => {
                let bytes = fetch(&package.url).with_context(|| format!("downloading {key}"))?;
                let digest = compute(&bytes, &package.integrity)
                    .with_context(|| format!("verifying {key} ({})", package.url))?;
                memo.insert(cache_key, digest.clone());
                digest
            }
        };
        package.sha256 = Some(digest.sha256);
        package.size_bytes = Some(digest.size_bytes);
    }
    Ok(())
}

/// Carries over valid `(sha256, size_bytes)` pairs from `existing` onto HTTP `packages` whenever
/// a package's `(url, integrity)` is unchanged, avoiding redundant downloads and keeping `--check`
/// offline.
pub fn reuse(packages: &mut Packages, existing: &Packages) {
    let cached: HashMap<(&str, &str), (&str, u64)> = existing
        .packages
        .values()
        .filter(|package| is_http(&package.url) && has_valid_digest(package))
        .map(|package| {
            let sha256 = package.sha256.as_deref().unwrap();
            let size_bytes = package.size_bytes.unwrap();
            ((package.url.as_str(), package.integrity.as_str()), (sha256, size_bytes))
        })
        .collect();
    for package in packages.packages.values_mut() {
        if !is_http(&package.url) || has_valid_digest(package) {
            continue;
        }
        if let Some(&(sha256, size_bytes)) =
            cached.get(&(package.url.as_str(), package.integrity.as_str()))
        {
            package.sha256 = Some(sha256.to_string());
            package.size_bytes = Some(size_bytes);
        }
    }
}

/// Validates serialized lockfile `current` against `packages` offline by reusing valid HTTP
/// digests from `current` and requiring every HTTP package to carry a valid digest.
pub fn check_lock(packages: &mut Packages, current: &str) -> Result<bool> {
    if let Ok(existing) = serde_json::from_str::<Packages>(current) {
        reuse(packages, &existing);
    }
    let complete = packages
        .packages
        .values()
        .all(|package| !is_http(&package.url) || has_valid_digest(package));
    Ok(complete && current == packages.to_json()?)
}

/// Verifies `bytes` against its SRI `integrity` string and returns its hex SHA-256 and byte length.
pub fn compute(bytes: &[u8], integrity: &str) -> Result<TarballDigest> {
    verify_integrity(bytes, integrity)?;
    Ok(TarballDigest { sha256: hex_lower(&Sha256::digest(bytes)), size_bytes: bytes.len() as u64 })
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Downloads a tarball with `curl`, which already honors the machine's proxy and certificate setup.
pub fn download(url: &str) -> Result<Vec<u8>> {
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

/// Whether `url` uses an HTTP or HTTPS scheme (case-insensitive).
pub fn is_http(url: &str) -> bool {
    url.get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
        || url.get(..8).is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
}

/// Whether `hash` is a 64-character lowercase hexadecimal SHA-256 digest.
pub fn is_hex_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `package` carries both a valid lowercase hex SHA-256 and a recorded byte length.
pub fn has_valid_digest(package: &Package) -> bool {
    package.sha256.as_deref().is_some_and(is_hex_sha256) && package.size_bytes.is_some()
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
