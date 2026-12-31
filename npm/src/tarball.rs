//! Finds the package inside an npm tarball, whose top-level directory can have any name.

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use std::collections::BTreeSet;
use tar::Archive;

const MANIFEST: &str = "package.json";

/// The directory that holds the package: a top-level one such as `package` or `./package`, spelled as
/// in the tarball, or empty if the package is not in a directory.
///
/// Fails when several places could be the package, or when unpacking would miss some of its files.
pub fn package_root(tarball: &[u8]) -> Result<String> {
    let files = file_paths(tarball)?;
    let mut roots = BTreeSet::new();
    for path in &files {
        roots.extend(manifest_root(path)?);
    }
    // Next to a `package.json` outside of any directory, others only describe parts of the package.
    let root = if roots.contains("") {
        ""
    } else {
        ensure!(roots.len() < 2, "the tarball has a {MANIFEST} in several places: {roots:?}");
        roots.pop_first().with_context(|| format!("no top-level directory has a {MANIFEST}"))?
    };
    ensure!(is_valid_strip_prefix(root), "cannot unpack a package from `{root}`");
    let name = without_dot(root);
    let is_missed = |path: &&String| {
        let is_inside = without_dot(path).split_once('/').is_some_and(|(top, _)| top == name);
        is_inside && !path.starts_with(&format!("{root}/"))
    };
    let missed = files.iter().find(is_missed);
    ensure!(missed.is_none(), "`{}` is not spelled like `{root}`", missed.unwrap());
    Ok(root.to_string())
}

/// Whether `prefix` is a result of [`package_root`] that is safe in build files and `tar` commands.
pub fn is_valid_strip_prefix(prefix: &str) -> bool {
    let name = without_dot(prefix);
    let is_unsafe = |character: char| {
        character.is_ascii_control() || matches!(character, '/' | '*' | '?' | '[' | '"' | '\\')
    };
    let is_name = !matches!(name, "" | "." | "..") && !name.starts_with('-');
    prefix.is_empty() || (is_name && !name.contains(is_unsafe))
}

fn file_paths(tarball: &[u8]) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for entry in Archive::new(GzDecoder::new(tarball)).entries()? {
        let entry = entry?;
        if entry.header().entry_type().is_file() {
            paths.push(String::from_utf8_lossy(&entry.path_bytes()).into_owned());
        }
    }
    Ok(paths)
}

/// The directory of `path` if it is a `package.json` that could be the package's own.
fn manifest_root(path: &str) -> Result<Option<&str>> {
    let (directory, file) = path.rsplit_once('/').unwrap_or((".", path));
    if file != MANIFEST {
        return Ok(None);
    }
    let names: Vec<_> = directory.split('/').collect();
    let names = names.strip_prefix(&["."]).unwrap_or(&names);
    let is_plain = names.iter().all(|name| !matches!(*name, "" | "." | ".."));
    ensure!(is_plain, "unusual path `{path}` in the tarball");
    Ok(match names.len() {
        0 => Some(""),
        1 => Some(directory),
        _ => None,
    })
}

fn without_dot(path: &str) -> &str {
    path.strip_prefix("./").unwrap_or(path)
}
