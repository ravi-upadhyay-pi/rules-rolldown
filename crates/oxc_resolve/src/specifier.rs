// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::ResolveError;

/// Parsed module specifier split into its path portion and optional `?query` / `#fragment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitSpecifier<'a> {
    pub raw: &'a str,
    pub path: &'a str,
    /// Query string without leading `?`, if present before any `#`.
    pub query: Option<&'a str>,
    /// Fragment string without leading `#`, if present.
    pub fragment: Option<&'a str>,
}

impl<'a> SplitSpecifier<'a> {
    /// Returns the original `?query#fragment` suffix starting after `path`.
    pub fn suffix(&self) -> &'a str {
        &self.raw[self.path.len()..]
    }
}

/// Splits `raw` at the first `?` or `#`, preserving query and fragment parts cleanly.
pub fn split_specifier(raw: &str) -> SplitSpecifier<'_> {
    let q_pos = raw.find('?');
    let h_pos = raw.find('#');
    match (q_pos, h_pos) {
        (Some(q), Some(h)) if q < h => SplitSpecifier {
            raw,
            path: &raw[..q],
            query: Some(&raw[q + 1..h]),
            fragment: Some(&raw[h + 1..]),
        },
        (_, Some(h)) => SplitSpecifier {
            raw,
            path: &raw[..h],
            query: None,
            fragment: Some(&raw[h + 1..]),
        },
        (Some(q), None) => SplitSpecifier {
            raw,
            path: &raw[..q],
            query: Some(&raw[q + 1..]),
            fragment: None,
        },
        (None, None) => SplitSpecifier {
            raw,
            path: raw,
            query: None,
            fragment: None,
        },
    }
}

/// Returns true if `path` is an explicit relative specifier (`./`, `../`, `.`, or `..`).
pub fn is_relative_specifier(path: &str) -> bool {
    path == "." || path == ".." || path.starts_with("./") || path.starts_with("../")
}

/// Returns true if `path` explicitly targets a directory (`"."`, `".."`, trailing `"/"`, `"/."`, or `"/.."`).
pub fn is_directory_only_specifier(path: &str) -> bool {
    path == "."
        || path == ".."
        || path.ends_with('/')
        || path.ends_with("/.")
        || path.ends_with("/..")
}

/// Strips a configured workspace prefix (e.g. `"my_ws"` strips `"my_ws/"`).
pub fn strip_workspace_prefix<'a>(spec_path: &'a str, workspace_prefix: &str) -> Option<&'a str> {
    let trimmed = workspace_prefix.trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    spec_path
        .strip_prefix(trimmed)
        .and_then(|rest| rest.strip_prefix('/'))
}

/// Normalizes a workspace-relative path, collapsing `.` and `..` and failing if it escapes root.
pub fn normalize_workspace_path(
    path: &str,
    raw_spec: &str,
    importer: Option<&str>,
) -> Result<String, ResolveError> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(ResolveError::EscapesWorkspaceRoot {
                        specifier: raw_spec.to_string(),
                        importer: importer.map(str::to_string),
                    });
                }
            }
            normal => parts.push(normal),
        }
    }
    Ok(parts.join("/"))
}

/// Joins a relative specifier against `importer_short_path`'s directory and normalizes it.
pub fn join_relative_path(
    importer_short_path: &str,
    rel_spec_path: &str,
    raw_spec: &str,
) -> Result<String, ResolveError> {
    let base_dir = match importer_short_path.rfind('/') {
        Some(idx) => &importer_short_path[..idx],
        None => "",
    };
    let joined = if base_dir.is_empty() {
        rel_spec_path.to_string()
    } else {
        format!("{base_dir}/{rel_spec_path}")
    };
    normalize_workspace_path(&joined, raw_spec, Some(importer_short_path))
}

/// Strips a known JS/TS/declaration extension from a workspace short path.
pub fn strip_known_ext(path: &str) -> &str {
    for suffix in [
        ".d.mts", ".d.ts", ".tsx", ".ts", ".mts", ".jsx", ".js", ".mjs", ".cjs",
    ] {
        if let Some(stem) = path.strip_suffix(suffix) {
            return stem;
        }
    }
    path
}
