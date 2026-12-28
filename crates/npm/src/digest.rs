//! Computes and caches tarball SHA-256 hashes and byte sizes for Buck2's `download_file`.

use crate::packages::Packages;
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::process::Command;

/// Content digest that Buck2 needs to look up or verify a remote tarball natively.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TarballDigest {
    pub sha256: String,
    pub size_bytes: u64,
}

/// Fills missing `sha256` and `size_bytes` on HTTP packages by reusing matching entries from
/// `existing` first, then fetching any remaining tarballs and verifying their `integrity`.
pub fn populate(
    packages: &mut Packages,
    existing: Option<&Packages>,
    fetch: &dyn Fn(&str) -> Result<Vec<u8>>,
) -> Result<()> {
    if let Some(existing) = existing {
        reuse(packages, existing);
    }
    for (key, package) in &mut packages.packages {
        if !is_http(&package.url) || (package.sha256.is_some() && package.size_bytes.is_some()) {
            continue;
        }
        let bytes = fetch(&package.url).with_context(|| format!("downloading {key}"))?;
        let digest = compute(&bytes, &package.integrity)
            .with_context(|| format!("verifying {key} ({})", package.url))?;
        package.sha256 = Some(digest.sha256);
        package.size_bytes = Some(digest.size_bytes);
    }
    Ok(())
}

/// Carries over valid `(sha256, size_bytes)` pairs from `existing` onto `packages` whenever a
/// package's `(url, integrity)` is unchanged, avoiding redundant downloads and keeping `--check`
/// offline.
pub fn reuse(packages: &mut Packages, existing: &Packages) {
    let cached: HashMap<(&str, &str), (&str, u64)> = existing
        .packages
        .values()
        .filter_map(|package| {
            let sha256 = package.sha256.as_deref().filter(|hash| is_hex_sha256(hash))?;
            let size_bytes = package.size_bytes?;
            Some(((package.url.as_str(), package.integrity.as_str()), (sha256, size_bytes)))
        })
        .collect();
    for package in packages.packages.values_mut() {
        if package.sha256.is_some() && package.size_bytes.is_some() {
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
    let output = Command::new("curl").args(["-fsSL", url]).output().context("running curl")?;
    ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(output.stdout)
}

fn is_http(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn is_hex_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Accepts any matching hash from a space-separated SRI list (`sha512-...`, `sha384-...`, `sha256-...`).
fn verify_integrity(bytes: &[u8], integrity: &str) -> Result<()> {
    for expected in integrity.split_whitespace() {
        let actual = match expected.split_once('-') {
            Some(("sha512", _)) => {
                format!("sha512-{}", BASE64_STANDARD.encode(Sha512::digest(bytes)))
            }
            Some(("sha384", _)) => {
                format!("sha384-{}", BASE64_STANDARD.encode(Sha384::digest(bytes)))
            }
            Some(("sha256", _)) => {
                format!("sha256-{}", BASE64_STANDARD.encode(Sha256::digest(bytes)))
            }
            _ => continue,
        };
        ensure!(actual == expected, "integrity mismatch: expected {expected}, got {actual}");
        return Ok(());
    }
    bail!("`{integrity}` has no sha256, sha384, or sha512 hash")
}
