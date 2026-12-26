//! Per-scope and bundle-level compile-time `define` isolation via `oxc_transformer_plugins`.

use crate::scoped_plugin::{id_in_short_path_set, lookup_by_short_path, norm_short_path};
use anyhow::{anyhow, Result};
use oxc_semantic::SemanticBuilder;
use oxc_transformer_plugins::{ReplaceGlobalDefines, ReplaceGlobalDefinesConfig};
use rolldown_plugin::{
    HookTransformAstArgs, HookTransformAstReturn, HookUsage, Plugin, PluginContext,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

pub struct ScopeDefineEntry {
    pub label: String,
    pub allowed_short_paths: FxHashSet<String>,
    pub defines: BTreeMap<String, String>,
}

pub struct BundleDefineEntry {
    pub label: String,
    pub defines: BTreeMap<String, String>,
    pub skip_short_paths: FxHashSet<String>,
}

#[derive(Debug)]
struct CompiledScopeDefines {
    scope_only: ReplaceGlobalDefinesConfig,
    with_bundle: Option<ReplaceGlobalDefinesConfig>,
}

/// Applies per-library `define` replacements strictly to each scope's owned source files, and
/// bundle-level `define` replacements only to non-prebundled files and keys not defined by that
/// library (in both prod and dev builds).
#[derive(Debug)]
pub struct ScopedDefinePlugin {
    configs: Vec<CompiledScopeDefines>,
    scope_by_short: FxHashMap<String, usize>,
    bundle_config: Option<ReplaceGlobalDefinesConfig>,
    bundle_skip_short_paths: FxHashSet<String>,
    short_by_fs: Arc<FxHashMap<PathBuf, String>>,
}

impl ScopedDefinePlugin {
    pub fn new(
        entries: &[ScopeDefineEntry],
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
    ) -> Result<Self> {
        Self::new_with_bundle_defines(entries, None, short_by_fs)
    }

    pub fn new_with_bundle_defines(
        entries: &[ScopeDefineEntry],
        bundle: Option<&BundleDefineEntry>,
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
    ) -> Result<Self> {
        let active_bundle = bundle.filter(|b| !b.defines.is_empty());
        let (bundle_config, bundle_skip_short_paths) = match active_bundle {
            Some(b) => (
                Some(compile_define_config(&b.label, &b.defines)?),
                b.skip_short_paths
                    .iter()
                    .map(|p| norm_short_path(p))
                    .collect(),
            ),
            None => (None, FxHashSet::default()),
        };
        let mut configs = Vec::new();
        let mut scope_by_short = FxHashMap::default();
        for entry in entries {
            if entry.defines.is_empty() {
                continue;
            }
            let scope_only = compile_define_config(&entry.label, &entry.defines)?;
            let with_bundle = match active_bundle {
                Some(b) => {
                    let mut merged: BTreeMap<String, String> = b
                        .defines
                        .iter()
                        .filter(|(k, _)| !entry.defines.contains_key(*k))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    if merged.is_empty() {
                        None
                    } else {
                        for (k, v) in &entry.defines {
                            merged.insert(k.clone(), v.clone());
                        }
                        Some(compile_define_config(&entry.label, &merged)?)
                    }
                }
                None => None,
            };
            let idx = configs.len();
            configs.push(CompiledScopeDefines {
                scope_only,
                with_bundle,
            });
            for sp in &entry.allowed_short_paths {
                scope_by_short.insert(norm_short_path(sp), idx);
            }
        }
        Ok(Self {
            configs,
            scope_by_short,
            bundle_config,
            bundle_skip_short_paths,
            short_by_fs,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.configs.is_empty() && self.bundle_config.is_none()
    }

    fn config_for_id(&self, id: &str) -> Option<&ReplaceGlobalDefinesConfig> {
        let skip_bundle =
            id_in_short_path_set(id, &self.short_by_fs, &self.bundle_skip_short_paths);
        if let Some(&idx) = lookup_by_short_path(id, &self.short_by_fs, &self.scope_by_short) {
            let entry = &self.configs[idx];
            if skip_bundle {
                return Some(&entry.scope_only);
            }
            return Some(entry.with_bundle.as_ref().unwrap_or(&entry.scope_only));
        }
        if skip_bundle {
            return None;
        }
        self.bundle_config.as_ref()
    }
}

fn compile_define_config(
    label: &str,
    defines: &BTreeMap<String, String>,
) -> Result<ReplaceGlobalDefinesConfig> {
    let pairs: Vec<(&str, &str)> = defines
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    ReplaceGlobalDefinesConfig::new(&pairs).map_err(|errs| {
        let rendered = errs
            .into_iter()
            .map(|d| d.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        anyhow!("{label}: invalid `define` entry: {rendered}")
    })
}

impl Plugin for ScopedDefinePlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("oxc:scoped-define")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::TransformAst
    }

    async fn transform_ast(
        &self,
        _ctx: &PluginContext,
        mut args: HookTransformAstArgs<'_>,
    ) -> HookTransformAstReturn {
        if args.id.starts_with('\0') {
            return Ok(args.ast);
        }
        let Some(cfg) = self.config_for_id(args.id).cloned() else {
            return Ok(args.ast);
        };
        args.ast.program.with_mut(|fields| {
            let scoping = SemanticBuilder::new()
                .build(fields.program)
                .semantic
                .into_scoping();
            let _ = ReplaceGlobalDefines::new(fields.allocator, cfg).build(scoping, fields.program);
        });
        Ok(args.ast)
    }
}
