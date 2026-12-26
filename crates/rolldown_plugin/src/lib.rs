// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Public plugin SDK bridging `rules-rolldown` plugin crates directly to real
//! `rolldown_plugin::Plugin` (`Arc<dyn Pluginable>`) with typed JSON options,
//! deterministic plugin specs, and registry registration helpers.

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::any::TypeId;
use std::collections::BTreeMap;
use std::sync::Arc;

pub use arcstr::ArcStr;
pub use rolldown_common::{ModuleType, Output, OutputAsset, OutputChunk, ResolvedExternal};
pub use rolldown_plugin::{
    HookAddonArgs, HookBuildEndArgs, HookBuildStartArgs, HookGenerateBundleArgs, HookLoadArgs,
    HookLoadOutput, HookLoadReturn, HookNoopReturn, HookRenderChunkArgs, HookRenderChunkOutput,
    HookRenderChunkReturn, HookResolveIdArgs, HookResolveIdOutput, HookResolveIdReturn,
    HookTransformArgs, HookTransformAstArgs, HookTransformAstReturn, HookTransformOutput,
    HookTransformReturn, HookUsage, Plugin, PluginHookMeta, PluginOrder, Pluginable,
    SharedLoadPluginContext, SharedTransformPluginContext,
};

/// Re-export of Rolldown's native `PluginContext` passed to plugin lifecycle hooks.
pub type RolldownPluginContext = rolldown_plugin::PluginContext;

/// Build context metadata exposed to `PluginFactory` implementations when creating a plugin.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginContext {
    /// Canonical target or bundle label (e.g. `"//examples/basic_app:ui"`).
    pub target_label: String,
    /// Effective build mode (`"bundle"`, `"lib"`, or `"dev"`).
    pub build_mode: String,
    /// Whether the build runs in development mode.
    pub dev_mode: bool,
    /// Optional workspace prefix (empty when unset).
    pub workspace_name: String,
    /// Extra key-value metadata passed by the host runner.
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

/// Declarative plugin attachment specification serialized in manifests.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginSpec {
    /// Canonical Rust plugin identifier (e.g. `"oxc_banner_plugin::OxcBannerPlugin"`).
    pub plugin: String,
    /// JSON configuration object deserialized into the plugin struct.
    #[serde(default)]
    pub options: Value,
    /// Fail fast when `true` and the plugin matched 0 files/assets during a build.
    #[serde(default = "default_track_usage")]
    pub track_usage: bool,
}

fn default_track_usage() -> bool {
    true
}

/// Factory trait producing a real Rolldown `Plugin` from JSON options and [`PluginContext`].
///
/// Any type implementing `rolldown_plugin::Plugin + serde::Deserialize` gets a blanket
/// [`PluginFactory`] implementation automatically via [`DeserializedPluginFactory`].
pub trait PluginFactory: Send + Sync {
    fn plugin_id(&self) -> &'static str;

    fn create(&self, options: &Value, ctx: &PluginContext) -> Result<Arc<dyn Pluginable>>;
}

/// Blanket factory adapting any `P: Plugin + DeserializeOwned + 'static` into a [`PluginFactory`].
#[derive(Debug, Clone, Copy)]
pub struct DeserializedPluginFactory<P> {
    plugin_id: &'static str,
    _marker: std::marker::PhantomData<fn() -> P>,
}

impl<P: Plugin + DeserializeOwned + 'static> DeserializedPluginFactory<P> {
    pub const fn new(plugin_id: &'static str) -> Self {
        Self {
            plugin_id,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<P: Plugin + DeserializeOwned + 'static> PluginFactory for DeserializedPluginFactory<P> {
    fn plugin_id(&self) -> &'static str {
        self.plugin_id
    }

    fn create(&self, options: &Value, ctx: &PluginContext) -> Result<Arc<dyn Pluginable>> {
        let opts = if options.is_null() {
            Value::Object(serde_json::Map::new())
        } else {
            options.clone()
        };
        let plugin: P = serde_json::from_value(opts).with_context(|| {
            format!(
                "failed to deserialize options for plugin '{}' on '{}': {options}",
                self.plugin_id, ctx.target_label
            )
        })?;
        Ok(Arc::new(plugin))
    }
}

/// Type-erased registration record for linking plugin crates into a synthesized `rolldown_cli`.
pub struct PluginRegistration {
    pub plugin_id: &'static str,
    pub type_id: TypeId,
    pub factory: Arc<dyn PluginFactory>,
}

impl PluginRegistration {
    /// Creates a registration for any `Plugin + DeserializeOwned` type.
    pub fn of<P: Plugin + DeserializeOwned + 'static>(plugin_id: &'static str) -> Self {
        Self {
            plugin_id,
            type_id: TypeId::of::<P>(),
            factory: Arc::new(DeserializedPluginFactory::<P>::new(plugin_id)),
        }
    }

    /// Creates a registration backed by a custom [`PluginFactory`].
    pub fn from_factory<F: PluginFactory + 'static>(factory: F) -> Self {
        Self {
            plugin_id: factory.plugin_id(),
            type_id: TypeId::of::<F>(),
            factory: Arc::new(factory),
        }
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[derive(Debug, Default, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct SamplePlugin {
        prefix: String,
    }

    impl Plugin for SamplePlugin {
        fn name(&self) -> Cow<'static, str> {
            Cow::Borrowed("sample")
        }

        fn register_hook_usage(&self) -> HookUsage {
            HookUsage::Transform
        }
    }

    #[test]
    fn pluginRegistration_ofValidOptions_createsRealRolldownPlugin() {
        let reg = PluginRegistration::of::<SamplePlugin>("sample::SamplePlugin");
        let ctx = PluginContext {
            target_label: "//pkg:lib".into(),
            build_mode: "bundle".into(),
            ..Default::default()
        };

        let plugin = reg
            .factory
            .create(&serde_json::json!({"prefix": "ok"}), &ctx)
            .unwrap();

        assert_eq!(plugin.call_name().as_ref(), "sample");
    }

    #[test]
    fn pluginRegistration_unknownField_returnsDeserializationError() {
        let reg = PluginRegistration::of::<SamplePlugin>("sample::SamplePlugin");
        let ctx = PluginContext {
            target_label: "//pkg:lib".into(),
            ..Default::default()
        };

        let err = reg
            .factory
            .create(&serde_json::json!({"unknown": 1}), &ctx)
            .err()
            .unwrap()
            .to_string();

        assert!(err.contains("failed to deserialize options"));
        assert!(err.contains("//pkg:lib"));
    }
}
