// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::ResolveError;
use rustc_hash::FxHashSet;
use std::collections::BTreeMap;

/// Exact npm-style `exports` boundary and optional `module_name` subpath map for a library.
///
/// Wildcard keys (e.g. `"./*"`) are rejected; every subpath must be declared explicitly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageExports {
    owner_label: String,
    module_name: Option<String>,
    subpaths: BTreeMap<String, String>,
    exported_paths: FxHashSet<String>,
}

impl PackageExports {
    /// Builds a validated `PackageExports` table from `{subpath: workspace_short_path}` entries.
    pub fn new(
        owner_label: impl Into<String>,
        module_name: Option<String>,
        exports: BTreeMap<String, String>,
    ) -> Result<Self, ResolveError> {
        let owner_label = owner_label.into();
        let module_name = module_name
            .map(|m| m.trim_matches('/').to_string())
            .filter(|m| !m.is_empty());
        let mut subpaths = BTreeMap::new();
        let mut exported_paths = FxHashSet::default();
        for (key, target) in exports {
            if key.contains('*') {
                return Err(ResolveError::WildcardExportNotAllowed {
                    owner: owner_label,
                    key,
                });
            }
            if key != "." && (!key.starts_with("./") || key.len() <= 2) {
                return Err(ResolveError::InvalidExportKey {
                    owner: owner_label,
                    key,
                });
            }
            let norm_target = target
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_string();
            exported_paths.insert(norm_target.clone());
            subpaths.insert(key, norm_target);
        }
        Ok(Self {
            owner_label,
            module_name,
            subpaths,
            exported_paths,
        })
    }

    pub fn owner_label(&self) -> &str {
        &self.owner_label
    }

    pub fn module_name(&self) -> Option<&str> {
        self.module_name.as_deref()
    }

    pub fn is_exported_path(&self, short_path: &str) -> bool {
        self.exported_paths.contains(short_path)
    }

    pub fn exported_paths(&self) -> &FxHashSet<String> {
        &self.exported_paths
    }

    pub fn exported_subpaths(&self) -> &BTreeMap<String, String> {
        &self.subpaths
    }

    /// Resolves an exact `module_name` or `module_name/<subpath>` specifier against `exports`.
    ///
    /// Returns `Ok(None)` if `spec_path` does not match this package's `module_name`.
    /// Returns `Err(ExportsBoundaryViolation)` if `spec_path` targets this `module_name` via an
    /// unexported subpath.
    pub fn resolve_module_specifier(
        &self,
        spec_path: &str,
        raw_spec: &str,
    ) -> Result<Option<&str>, ResolveError> {
        let Some(mod_name) = self.module_name.as_deref() else {
            return Ok(None);
        };
        let subpath_key = if spec_path == mod_name {
            ".".to_string()
        } else if let Some(sub) = spec_path
            .strip_prefix(mod_name)
            .and_then(|s| s.strip_prefix('/'))
        {
            format!("./{sub}")
        } else {
            return Ok(None);
        };
        match self.subpaths.get(&subpath_key) {
            Some(target) => Ok(Some(target.as_str())),
            None => Err(ResolveError::ExportsBoundaryViolation {
                specifier: raw_spec.to_string(),
                owner: self.owner_label.clone(),
                resolved_path: None,
                exported_subpaths: self.subpaths.keys().cloned().collect(),
                exported_files: self.sorted_exported_files(),
            }),
        }
    }

    /// Verifies that a directly resolved workspace short path is exposed in `exports`.
    pub fn check_direct_path(
        &self,
        resolved_short_path: &str,
        raw_spec: &str,
    ) -> Result<(), ResolveError> {
        if self.exported_paths.contains(resolved_short_path) {
            return Ok(());
        }
        Err(ResolveError::ExportsBoundaryViolation {
            specifier: raw_spec.to_string(),
            owner: self.owner_label.clone(),
            resolved_path: Some(resolved_short_path.to_string()),
            exported_subpaths: self.subpaths.keys().cloned().collect(),
            exported_files: self.sorted_exported_files(),
        })
    }

    fn sorted_exported_files(&self) -> Vec<String> {
        let mut files: Vec<String> = self.exported_paths.iter().cloned().collect();
        files.sort();
        files
    }
}

/// Longest-prefix-first module mapping table (`module_key -> workspace_root`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleMappings {
    entries: Vec<(String, String)>,
}

impl ModuleMappings {
    pub fn new(mappings: &BTreeMap<String, String>) -> Self {
        let mut entries: Vec<(String, String)> = mappings
            .iter()
            .map(|(k, v)| {
                (
                    k.trim_end_matches('/').to_string(),
                    v.trim_end_matches('/').to_string(),
                )
            })
            .filter(|(k, _)| !k.is_empty())
            .collect();
        entries.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Self { entries }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Yields candidate workspace paths matching `spec_path`, ordered longest-key first.
    pub fn candidates_for<'a>(&'a self, spec_path: &'a str) -> impl Iterator<Item = String> + 'a {
        self.entries.iter().filter_map(move |(mod_key, mod_root)| {
            if spec_path == mod_key {
                return Some(mod_root.clone());
            }
            spec_path
                .strip_prefix(mod_key.as_str())
                .and_then(|s| s.strip_prefix('/'))
                .map(|sub| {
                    if mod_root.is_empty() {
                        sub.to_string()
                    } else {
                        format!("{mod_root}/{sub}")
                    }
                })
        })
    }
}
