// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Per-scope and bundle-level compile-time `define` isolation via `oxc_transformer_plugins`.

use crate::scoped_plugin::{id_in_short_path_set, lookup_by_short_path};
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

/// Applies per-library `define` replacements strictly to each scope's owned source files, and
/// optional bundle-level `define` replacements to all non-excluded files (skipping prebundled
/// scopes in dev mode for prod/dev parity).
#[derive(Debug)]
pub struct ScopedDefinePlugin {
    configs: Vec<ReplaceGlobalDefinesConfig>,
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
        let mut configs = Vec::new();
        let mut scope_by_short = FxHashMap::default();
        for entry in entries {
            if entry.defines.is_empty() {
                continue;
            }
            let config = compile_define_config(&entry.label, &entry.defines)?;
            let idx = configs.len();
            configs.push(config);
            for sp in &entry.allowed_short_paths {
                scope_by_short.insert(sp.clone(), idx);
            }
        }
        let (bundle_config, bundle_skip_short_paths) = match bundle {
            Some(b) if !b.defines.is_empty() => (
                Some(compile_define_config(&b.label, &b.defines)?),
                b.skip_short_paths.clone(),
            ),
            _ => (None, FxHashSet::default()),
        };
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

    fn scope_config_for_id(&self, id: &str) -> Option<&ReplaceGlobalDefinesConfig> {
        lookup_by_short_path(id, &self.short_by_fs, &self.scope_by_short)
            .and_then(|&idx| self.configs.get(idx))
    }

    fn bundle_config_for_id(&self, id: &str) -> Option<&ReplaceGlobalDefinesConfig> {
        let cfg = self.bundle_config.as_ref()?;
        if id_in_short_path_set(id, &self.short_by_fs, &self.bundle_skip_short_paths) {
            return None;
        }
        Some(cfg)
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
        let scope_cfg = self.scope_config_for_id(args.id).cloned();
        let bundle_cfg = self.bundle_config_for_id(args.id).cloned();
        if scope_cfg.is_none() && bundle_cfg.is_none() {
            return Ok(args.ast);
        }
        args.ast.program.with_mut(|fields| {
            if let Some(cfg) = scope_cfg {
                let scoping = SemanticBuilder::new()
                    .build(fields.program)
                    .semantic
                    .into_scoping();
                let _ =
                    ReplaceGlobalDefines::new(fields.allocator, cfg).build(scoping, fields.program);
            }
            if let Some(cfg) = bundle_cfg {
                let scoping = SemanticBuilder::new()
                    .build(fields.program)
                    .semantic
                    .into_scoping();
                let _ =
                    ReplaceGlobalDefines::new(fields.allocator, cfg).build(scoping, fields.program);
            }
        });
        Ok(args.ast)
    }
}
