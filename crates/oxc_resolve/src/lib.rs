// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Build-system-agnostic TypeScript/JS/CSS module resolver for Bazel and Buck2 workspaces.
//!
//! Used by `oxc_depcheck` and `WorkspacePlugin` to share exact resolution rules for relative
//! imports, workspace-rooted imports, `module_name` + `exports` boundaries, and extension probing.

mod candidates;
mod exports;
mod specifier;

#[cfg(test)]
mod tests;

pub use candidates::{resolve_candidate, FileLookup, TS_DECL_EXTS, TS_IMPL_EXTS};
pub use exports::{ModuleMappings, PackageExports};
pub use specifier::{
    is_directory_only_specifier, is_relative_specifier, join_relative_path,
    normalize_workspace_path, split_specifier, strip_known_ext, strip_workspace_prefix,
    SplitSpecifier,
};

use rustc_hash::FxHashSet;
use std::error::Error;
use std::fmt;

/// Resolution mode controlling extension probing and bare-relative lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResolveMode {
    /// JavaScript / TypeScript module resolution (`bundler` mode; bare specifiers never resolve
    /// relative to the importer's directory).
    #[default]
    JsTs,
    /// CSS `@import` / `url(...)` and HTML asset resolution (enables bare-relative lookup such as
    /// `@import "base.css"` and `url("inter.woff2")`).
    CssOrHtml,
}

/// Configuration knobs for `oxc_resolve`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveOptions {
    /// Fail fast when ambiguous sibling extensions exist for the same stem (e.g. `foo.ts` and
    /// `foo.tsx` for `./foo`). Enabled by default.
    pub reject_sibling_ambiguity: bool,
    /// Optional workspace prefix stripped for workspace-rooted imports (e.g. `"my_ws"` strips
    /// `"my_ws/"`). Empty string disables prefix stripping.
    pub workspace_prefix: String,
}

impl Default for ResolveOptions {
    fn default() -> Self {
        Self {
            reject_sibling_ambiguity: true,
            workspace_prefix: String::new(),
        }
    }
}

/// Structured resolution errors shared across `oxc_depcheck` and Rolldown plugins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    EscapesWorkspaceRoot {
        specifier: String,
        importer: Option<String>,
    },
    AmbiguousSibling {
        specifier: String,
        candidates: Vec<String>,
    },
    ExportsBoundaryViolation {
        specifier: String,
        owner: String,
        resolved_path: Option<String>,
        exported_subpaths: Vec<String>,
        exported_files: Vec<String>,
    },
    WildcardExportNotAllowed {
        owner: String,
        key: String,
    },
    InvalidExportKey {
        owner: String,
        key: String,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EscapesWorkspaceRoot {
                specifier,
                importer,
            } => match importer {
                Some(imp) => {
                    write!(
                        f,
                        "relative import '{specifier}' from '{imp}' escapes workspace root"
                    )
                }
                None => write!(f, "import '{specifier}' escapes workspace root"),
            },
            Self::AmbiguousSibling {
                specifier,
                candidates,
            } => write!(
                f,
                "ambiguous sibling extensions for '{specifier}': {} — specify an explicit extension or remove the colliding file",
                candidates.join(", ")
            ),
            Self::ExportsBoundaryViolation {
                specifier,
                owner,
                resolved_path,
                exported_subpaths,
                exported_files,
            } => {
                let target_desc = match resolved_path {
                    Some(p) => format!("'{specifier}' (resolved to '{p}')"),
                    None => format!("'{specifier}'"),
                };
                write!(
                    f,
                    "cannot import {target_desc}: blocked by `exports` boundary of '{owner}' (exported subpaths: [{}], exported files: [{}])",
                    exported_subpaths.join(", "),
                    exported_files.join(", ")
                )
            }
            Self::WildcardExportNotAllowed { owner, key } => write!(
                f,
                "invalid `exports` key '{key}' on '{owner}': wildcard `*` exports are not allowed"
            ),
            Self::InvalidExportKey { owner, key } => write!(
                f,
                "invalid `exports` key '{key}' on '{owner}': keys must be '.' or start with './'"
            ),
        }
    }
}

impl Error for ResolveError {}

/// Outcome of resolving a specifier against a [`TargetScope`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedTarget {
    /// Resolved to a concrete canonical workspace short path.
    File(String),
    /// Resolved inside a declared directory artifact prefix.
    DirEntry { dir: String, candidate: String },
    /// Resolved to an exact bare module identifier.
    BareModule(String),
}

/// Resolvable metadata scope for a single target (`self` or a direct dependency).
#[derive(Debug, Clone, Default)]
pub struct TargetScope {
    pub label: String,
    pub owned_files: FxHashSet<String>,
    pub owned_dirs: Vec<String>,
    pub module_mappings: ModuleMappings,
    pub bare_modules: FxHashSet<String>,
    pub exports: Option<PackageExports>,
}

impl TargetScope {
    /// Creates a normalized `TargetScope`, ensuring exported paths are indexed in `owned_files`
    /// and `owned_dirs` have no trailing slashes.
    pub fn new(
        label: impl Into<String>,
        owned_files: impl IntoIterator<Item = String>,
        owned_dirs: impl IntoIterator<Item = String>,
        module_mappings: ModuleMappings,
        bare_modules: impl IntoIterator<Item = String>,
        exports: Option<PackageExports>,
    ) -> Self {
        let mut file_set: FxHashSet<String> = owned_files
            .into_iter()
            .map(|p| {
                p.trim_start_matches("./")
                    .trim_start_matches('/')
                    .to_string()
            })
            .filter(|p| !p.is_empty())
            .collect();
        if let Some(exp) = &exports {
            for path in exp.exported_paths() {
                file_set.insert(path.clone());
            }
        }
        let mut dirs: Vec<String> = owned_dirs
            .into_iter()
            .map(|d| d.trim_matches('/').to_string())
            .filter(|d| !d.is_empty())
            .collect();
        dirs.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        dirs.dedup();
        Self {
            label: label.into(),
            owned_files: file_set,
            owned_dirs: dirs,
            module_mappings,
            bare_modules: bare_modules.into_iter().filter(|m| !m.is_empty()).collect(),
            exports,
        }
    }

    /// Resolves `spec` within this target scope.
    ///
    /// Set `enforce_exports = false` for intra-library (`self`) imports and `true` for consumers.
    pub fn resolve_specifier(
        &self,
        spec: &SplitSpecifier<'_>,
        importer_short_path: Option<&str>,
        mode: ResolveMode,
        options: &ResolveOptions,
        enforce_exports: bool,
    ) -> Result<Option<ResolvedTarget>, ResolveError> {
        let spec_path = spec.path;
        if spec_path.is_empty() {
            return Ok(None);
        }
        if is_relative_specifier(spec_path) {
            let Some(importer) = importer_short_path else {
                return Ok(None);
            };
            let joined = join_relative_path(importer, spec_path, spec.raw)?;
            let dir_only = is_directory_only_specifier(spec_path);
            return self.resolve_workspace_candidate(
                &joined,
                dir_only,
                mode,
                options,
                enforce_exports,
                spec.raw,
            );
        }
        if let Some(rest) = strip_workspace_prefix(spec_path, &options.workspace_prefix) {
            let norm = normalize_workspace_path(rest, spec.raw, importer_short_path)?;
            let dir_only = is_directory_only_specifier(rest);
            return self.resolve_workspace_candidate(
                &norm,
                dir_only,
                mode,
                options,
                enforce_exports,
                spec.raw,
            );
        }
        if mode == ResolveMode::CssOrHtml && !spec_path.starts_with('/') {
            if let Some(importer) = importer_short_path {
                let joined = join_relative_path(importer, spec_path, spec.raw)?;
                let dir_only = is_directory_only_specifier(spec_path);
                if let Some(hit) = self.resolve_workspace_candidate(
                    &joined,
                    dir_only,
                    mode,
                    options,
                    enforce_exports,
                    spec.raw,
                )? {
                    return Ok(Some(hit));
                }
            }
        }
        if let Some(exp) = &self.exports {
            if let Some(target_file) = exp.resolve_module_specifier(spec_path, spec.raw)? {
                return Ok(Some(ResolvedTarget::File(target_file.to_string())));
            }
        }
        if self.bare_modules.contains(spec_path) {
            return Ok(Some(ResolvedTarget::BareModule(spec_path.to_string())));
        }
        for mapped in self.module_mappings.candidates_for(spec_path) {
            let norm = normalize_workspace_path(&mapped, spec.raw, importer_short_path)?;
            let dir_only = is_directory_only_specifier(&mapped);
            if let Some(hit) = self.resolve_workspace_candidate(
                &norm,
                dir_only,
                mode,
                options,
                enforce_exports,
                spec.raw,
            )? {
                return Ok(Some(hit));
            }
        }
        Ok(None)
    }

    fn resolve_workspace_candidate(
        &self,
        candidate: &str,
        dir_only: bool,
        mode: ResolveMode,
        options: &ResolveOptions,
        enforce_exports: bool,
        raw_spec: &str,
    ) -> Result<Option<ResolvedTarget>, ResolveError> {
        if let Some(resolved) = resolve_candidate(
            &self.owned_files,
            candidate,
            dir_only,
            mode,
            options,
            raw_spec,
        )? {
            if enforce_exports {
                if let Some(exp) = &self.exports {
                    exp.check_direct_path(&resolved, raw_spec)?;
                }
            }
            return Ok(Some(ResolvedTarget::File(resolved)));
        }
        if let Some(dir) = self.match_owned_dir(candidate) {
            if enforce_exports {
                if let Some(exp) = &self.exports {
                    exp.check_direct_path(candidate, raw_spec)?;
                }
            }
            return Ok(Some(ResolvedTarget::DirEntry {
                dir: dir.to_string(),
                candidate: candidate.to_string(),
            }));
        }
        Ok(None)
    }

    fn match_owned_dir(&self, candidate: &str) -> Option<&str> {
        self.owned_dirs.iter().map(String::as_str).find(|dir| {
            candidate == *dir
                || candidate
                    .strip_prefix(dir)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}
