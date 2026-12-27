//! Verifies and unpacks npm tarballs.

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::fs::{self, Permissions};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use tar::Archive;

use crate::manifest::write_file;

/// Unpacks `tarball` into `out` without its top-level directory, after checking `integrity`.
pub fn unpack(tarball: &Path, integrity: &str, out: &Path) -> Result<()> {
    let bytes = fs::read(tarball).with_context(|| format!("reading {}", tarball.display()))?;
    verify(&bytes, integrity).with_context(|| tarball.display().to_string())?;
    for entry in Archive::new(GzDecoder::new(bytes.as_slice())).entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path: PathBuf = entry.path()?.components().skip(1).collect();
        ensure!(
            path.components().all(|part| matches!(part, Component::Normal(_))),
            "unsafe path {} in {}",
            path.display(),
            tarball.display()
        );
        let mut content = Vec::new();
        entry.read_to_end(&mut content)?;
        let file = out.join(path);
        write_file(&file, content)?;
        if entry.header().mode()? & 0o111 != 0 {
            fs::set_permissions(&file, Permissions::from_mode(0o755))?;
        }
    }
    ensure!(out.join("package.json").is_file(), "{} has no package.json", tarball.display());
    Ok(())
}

/// Accepts any one matching hash from a space-separated `sha512-…` list.
fn verify(bytes: &[u8], integrity: &str) -> Result<()> {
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
