//! Bundle plugin that starts every JavaScript file with fixed text, such as a license notice.

use rules_rolldown::plugin::rolldown::{HookAddonArgs, HookInjectionOutputReturn, HookUsage};
use rules_rolldown::plugin::{BundlePlugin, PluginContext, Registry};
use serde::Deserialize;
use std::borrow::Cow;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Banner {
    text: String,
}

/// Registers `plugin("banner", text = "…")`.
pub fn register(registry: &mut Registry) {
    registry.bundle::<Banner, _>("banner", |banner, _| banner);
}

impl BundlePlugin for Banner {
    fn name(&self) -> Cow<'static, str> {
        "banner".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Banner
    }

    async fn banner(
        &self,
        _ctx: &PluginContext,
        _args: &HookAddonArgs,
    ) -> HookInjectionOutputReturn {
        Ok(Some(self.text.clone()))
    }
}
