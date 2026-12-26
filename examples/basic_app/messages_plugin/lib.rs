//! Gathers `t("…")` calls from libraries and serves them to the bundle as `virtual:messages`.

use rules_rolldown::plugin::rolldown::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, SharedLoadPluginContext,
};
use rules_rolldown::plugin::{
    BundlePlugin, Collected, LibraryPlugin, Module, PluginContext, Registry,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::borrow::Cow;

pub fn register(registry: &mut Registry) {
    registry.library::<FindMessages>("messages");
    registry.bundle::<Map<String, Value>, _>("messages", |_, collected| Messages::new(collected));
}

#[derive(Deserialize)]
struct FindMessages {}

impl LibraryPlugin for FindMessages {
    fn files(&self) -> Vec<String> {
        vec!["**/*.tsx".into()]
    }

    fn collect(&self, module: &Module) -> anyhow::Result<Option<Value>> {
        let calls = module.code.split("t(\"").skip(1);
        let messages: Vec<_> = calls.filter_map(|call| call.split('"').next()).collect();
        Ok((!messages.is_empty()).then(|| json!(messages)))
    }
}

/// A stand-in for real translations: every message in capitals.
#[derive(Debug)]
struct Messages(Map<String, Value>);

impl Messages {
    fn new(collected: Collected) -> Messages {
        let messages = collected.0.iter().flat_map(|(_, found)| found.as_array()).flatten();
        let messages = messages.filter_map(Value::as_str);
        Messages(messages.map(|text| (text.into(), json!(text.to_uppercase()))).collect())
    }
}

const ID: &str = "\0messages";

impl BundlePlugin for Messages {
    fn name(&self) -> Cow<'static, str> {
        "messages".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok((args.specifier == "virtual:messages").then(|| HookResolveIdOutput::from_id(ID)))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        Ok((args.id == ID).then(|| HookLoadOutput {
            code: format!("export default {};", json!(self.0)).into(),
            ..Default::default()
        }))
    }
}
