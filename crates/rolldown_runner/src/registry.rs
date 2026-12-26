// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use crate::scoped_plugin::{PluginScope, PluginUsageTracker, ScopedPlugin};
use anyhow::{anyhow, bail, Context, Result};
use rolldown_plugin::{Plugin, Pluginable};
use rustc_hash::FxHashMap;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::any::TypeId;
use std::path::PathBuf;
use std::sync::Arc;

/// Instantiated Rolldown plugin paired with its optional usage tracker.
pub struct InstantiatedPlugin {
    pub plugin: Arc<dyn Pluginable>,
    pub tracker: Option<Arc<PluginUsageTracker>>,
}

type PluginFactoryFn = fn(
    plugin_id: &'static str,
    options: &Value,
    scope: Option<PluginScope>,
    short_by_fs: Arc<FxHashMap<PathBuf, String>>,
    track_usage: bool,
    scope_label: String,
) -> Result<InstantiatedPlugin>;

/// Registry mapping canonical `plugin_id` strings to concrete Rust `Plugin` factories.
///
/// Built by composable `rolldown_cli` targets and queried at runtime from `OxcManifest`
/// (`bundle_plugins` and per-library `scopes`).
#[derive(Default)]
pub struct PluginRegistry {
    entries: FxHashMap<&'static str, (TypeId, PluginFactoryFn)>,
}

impl PluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `P` under `plugin_id`.
    ///
    /// Re-registering the exact same `(plugin_id, TypeId)` is idempotent so diamond
    /// `rolldown_cli(deps = [...])` graphs sharing a common ancestor CLI compose cleanly.
    /// Registering a different Rust type under an existing `plugin_id` fails immediately.
    pub fn register<P: Plugin + DeserializeOwned + 'static>(
        &mut self,
        plugin_id: &'static str,
    ) -> Result<()> {
        let type_id = TypeId::of::<P>();
        let factory: PluginFactoryFn = |id, opts, scope, short_by_fs, track_usage, scope_label| {
            let normalized = if opts.is_null() {
                Value::Object(serde_json::Map::new())
            } else {
                opts.clone()
            };
            let inner: P = serde_json::from_value(normalized).with_context(|| {
                format!(
                    "failed to deserialize options for plugin '{id}' on '{scope_label}': {opts}"
                )
            })?;
            let (wrapped, tracker) = ScopedPlugin::new_with_options(
                id,
                opts,
                inner,
                scope,
                short_by_fs,
                track_usage,
                scope_label,
            );
            Ok(InstantiatedPlugin {
                plugin: Arc::new(wrapped),
                tracker,
            })
        };
        if let Some((existing_type, _)) = self.entries.get(plugin_id) {
            if *existing_type != type_id {
                bail!(
                    "rolldown_cli: conflicting registration for plugin_id '{plugin_id}' (already bound to a different Rust type)"
                );
            }
            return Ok(());
        }
        self.entries.insert(plugin_id, (type_id, factory));
        Ok(())
    }

    pub fn contains(&self, plugin_id: &str) -> bool {
        self.entries.contains_key(plugin_id)
    }

    pub fn registered_ids(&self) -> Vec<&'static str> {
        let mut ids: Vec<&'static str> = self.entries.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Instantiates a bundle-level (unscoped) plugin from the registry.
    pub fn instantiate_bundle(
        &self,
        plugin_id: &str,
        options: &Value,
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
        track_usage: bool,
        target_label: &str,
    ) -> Result<InstantiatedPlugin> {
        self.instantiate(
            plugin_id,
            options,
            None,
            short_by_fs,
            track_usage,
            target_label,
        )
    }

    /// Instantiates a library-scoped plugin restricted to `scope`'s allowlist.
    pub fn instantiate_scoped(
        &self,
        plugin_id: &str,
        options: &Value,
        scope: PluginScope,
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
        track_usage: bool,
    ) -> Result<InstantiatedPlugin> {
        let label = scope.label.clone();
        self.instantiate(
            plugin_id,
            options,
            Some(scope),
            short_by_fs,
            track_usage,
            &label,
        )
    }

    fn instantiate(
        &self,
        plugin_id: &str,
        options: &Value,
        scope: Option<PluginScope>,
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
        track_usage: bool,
        scope_label: &str,
    ) -> Result<InstantiatedPlugin> {
        let (canonical_id, (_, factory)) =
            self.entries.get_key_value(plugin_id).ok_or_else(|| {
                anyhow!(
                    "{scope_label}: plugin '{plugin_id}' is not registered in this rolldown_cli (registered: [{}])",
                    self.registered_ids().join(", ")
                )
            })?;
        factory(
            canonical_id,
            options,
            scope,
            short_by_fs,
            track_usage,
            scope_label.to_string(),
        )
    }
}
