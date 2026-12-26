// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::{ResolveError, ResolveMode, ResolveOptions};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// TS `bundler` extension priority for implementation files (`.ts` before `.tsx`, `.js` before `.jsx`).
pub const TS_IMPL_EXTS: &[&str] = &[
    ".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".cjs", ".json",
];

/// TS `bundler` declaration fallback extensions when no implementation file exists.
pub const TS_DECL_EXTS: &[&str] = &[".d.ts", ".d.mts"];

/// Read-only lookup over canonical workspace short paths (e.g. `"pkg/sub/foo.ts"`).
pub trait FileLookup {
    fn contains_file(&self, short_path: &str) -> bool;
}

impl<T: FileLookup + ?Sized> FileLookup for &T {
    fn contains_file(&self, short_path: &str) -> bool {
        (**self).contains_file(short_path)
    }
}

impl FileLookup for FxHashSet<String> {
    fn contains_file(&self, short_path: &str) -> bool {
        self.contains(short_path)
    }
}

impl FileLookup for HashSet<String> {
    fn contains_file(&self, short_path: &str) -> bool {
        self.contains(short_path)
    }
}

impl FileLookup for BTreeSet<String> {
    fn contains_file(&self, short_path: &str) -> bool {
        self.contains(short_path)
    }
}

impl<V> FileLookup for FxHashMap<String, V> {
    fn contains_file(&self, short_path: &str) -> bool {
        self.contains_key(short_path)
    }
}

impl<V> FileLookup for HashMap<String, V> {
    fn contains_file(&self, short_path: &str) -> bool {
        self.contains_key(short_path)
    }
}

impl<V> FileLookup for BTreeMap<String, V> {
    fn contains_file(&self, short_path: &str) -> bool {
        self.contains_key(short_path)
    }
}

/// Resolves a normalized workspace short-path `candidate` against `files`.
///
/// Honors TS `bundler` extension priority, `.js`/`.jsx`/`.mjs` extension-family remapping,
/// sibling-extension ambiguity detection, file-beats-directory-index precedence, and
/// `ResolveMode::CssOrHtml` vs `ResolveMode::JsTs` probing.
pub fn resolve_candidate<F: FileLookup + ?Sized>(
    files: &F,
    candidate: &str,
    dir_only: bool,
    mode: ResolveMode,
    options: &ResolveOptions,
    raw_spec: &str,
) -> Result<Option<String>, ResolveError> {
    match mode {
        ResolveMode::JsTs => resolve_js_ts_candidate(files, candidate, dir_only, options, raw_spec),
        ResolveMode::CssOrHtml => Ok(resolve_css_html_candidate(files, candidate, dir_only)),
    }
}

fn resolve_js_ts_candidate<F: FileLookup + ?Sized>(
    files: &F,
    candidate: &str,
    dir_only: bool,
    options: &ResolveOptions,
    raw_spec: &str,
) -> Result<Option<String>, ResolveError> {
    if !dir_only && !candidate.is_empty() {
        if let Some(stem) = candidate.strip_suffix(".js") {
            if let Some(found) = resolve_remapped_family(
                files,
                stem,
                &[".ts", ".tsx"],
                ".js",
                &[".jsx"],
                &[".d.ts"],
                options,
                raw_spec,
            )? {
                return Ok(Some(found));
            }
        } else if let Some(stem) = candidate.strip_suffix(".jsx") {
            if let Some(found) = resolve_remapped_family(
                files,
                stem,
                &[".tsx", ".ts"],
                ".jsx",
                &[".js"],
                &[".d.ts"],
                options,
                raw_spec,
            )? {
                return Ok(Some(found));
            }
        } else if let Some(stem) = candidate.strip_suffix(".mjs") {
            if let Some(found) = resolve_remapped_family(
                files,
                stem,
                &[".mts"],
                ".mjs",
                &[],
                &[".d.mts"],
                options,
                raw_spec,
            )? {
                return Ok(Some(found));
            }
        } else {
            if files.contains_file(candidate) {
                return Ok(Some(candidate.to_string()));
            }
            if let Some(found) = resolve_stem(files, candidate, options, raw_spec)? {
                return Ok(Some(found));
            }
        }
    }
    let index_stem = if candidate.is_empty() {
        "index".to_string()
    } else {
        format!("{}/index", candidate.trim_end_matches('/'))
    };
    resolve_stem(files, &index_stem, options, raw_spec)
}

#[allow(clippy::too_many_arguments)]
fn resolve_remapped_family<F: FileLookup + ?Sized>(
    files: &F,
    stem: &str,
    ts_exts: &[&str],
    exact_js_ext: &str,
    fallback_js_exts: &[&str],
    decl_exts: &[&str],
    options: &ResolveOptions,
    raw_spec: &str,
) -> Result<Option<String>, ResolveError> {
    let mut ts_matches = collect_matching(files, stem, ts_exts);
    let exact_js = format!("{stem}{exact_js_ext}");
    let has_exact_js = files.contains_file(&exact_js);
    if !ts_matches.is_empty() {
        if has_exact_js {
            ts_matches.push(exact_js);
        }
        return pick_or_ambiguity(ts_matches, options, raw_spec);
    }
    if has_exact_js {
        return Ok(Some(exact_js));
    }
    let fallback_matches = collect_matching(files, stem, fallback_js_exts);
    if !fallback_matches.is_empty() {
        return pick_or_ambiguity(fallback_matches, options, raw_spec);
    }
    let decl_matches = collect_matching(files, stem, decl_exts);
    if !decl_matches.is_empty() {
        return pick_or_ambiguity(decl_matches, options, raw_spec);
    }
    Ok(None)
}

fn resolve_stem<F: FileLookup + ?Sized>(
    files: &F,
    stem: &str,
    options: &ResolveOptions,
    raw_spec: &str,
) -> Result<Option<String>, ResolveError> {
    let impl_matches = collect_matching(files, stem, TS_IMPL_EXTS);
    if !impl_matches.is_empty() {
        return pick_or_ambiguity(impl_matches, options, raw_spec);
    }
    let decl_matches = collect_matching(files, stem, TS_DECL_EXTS);
    if !decl_matches.is_empty() {
        return pick_or_ambiguity(decl_matches, options, raw_spec);
    }
    Ok(None)
}

fn collect_matching<F: FileLookup + ?Sized>(files: &F, stem: &str, exts: &[&str]) -> Vec<String> {
    exts.iter()
        .map(|ext| format!("{stem}{ext}"))
        .filter(|path| files.contains_file(path))
        .collect()
}

fn pick_or_ambiguity(
    matches: Vec<String>,
    options: &ResolveOptions,
    raw_spec: &str,
) -> Result<Option<String>, ResolveError> {
    if matches.len() > 1 && options.reject_sibling_ambiguity {
        return Err(ResolveError::AmbiguousSibling {
            specifier: raw_spec.to_string(),
            candidates: matches,
        });
    }
    Ok(matches.into_iter().next())
}

fn resolve_css_html_candidate<F: FileLookup + ?Sized>(
    files: &F,
    candidate: &str,
    dir_only: bool,
) -> Option<String> {
    if !dir_only && !candidate.is_empty() {
        if files.contains_file(candidate) {
            return Some(candidate.to_string());
        }
        let css_candidate = format!("{candidate}.css");
        if files.contains_file(&css_candidate) {
            return Some(css_candidate);
        }
    }
    let index_css = if candidate.is_empty() {
        "index.css".to_string()
    } else {
        format!("{}/index.css", candidate.trim_end_matches('/'))
    };
    if files.contains_file(&index_css) {
        return Some(index_css);
    }
    None
}
