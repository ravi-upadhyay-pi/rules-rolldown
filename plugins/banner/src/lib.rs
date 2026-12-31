//! Bundle plugin that starts every JavaScript file with fixed text, such as a license notice.

use anyhow::Result;
use rolldown_plugin_api::rolldown::{HookAddonArgs, HookInjectionOutputReturn, HookUsage};
use rolldown_plugin_api::{BundleContext, BundlePlugin, Registry};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Banner {
    text: String,
}

/// Registers the plugin behind `banner_plugin`.
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.bundle::<Banner, _>("banner", |banner, _, _| banner)
}

impl BundlePlugin for Banner {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Banner
    }

    async fn banner(
        &self,
        _ctx: &BundleContext,
        _args: &HookAddonArgs,
    ) -> HookInjectionOutputReturn {
        Ok(Some(self.text.clone()))
    }
}
