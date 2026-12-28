//! Gathers `t("…")` calls from libraries and serves them to the bundle as `virtual:messages`, or
//! writes translations over the calls when a library names a file of them.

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
use std::fs;
use std::path::PathBuf;

pub fn register(registry: &mut Registry) {
    registry.library::<FindMessages>("messages");
    registry.bundle::<Map<String, Value>, _>("messages", |_, collected| Messages::new(collected));
}

/// Library-side `messages` plugin: collects `t("...")` calls for the bundle and optionally
/// rewrites them inline when `translations` is configured.
#[derive(Deserialize)]
struct FindMessages {
    /// JSON file of message to translation, bound via `plugin(..., inputs = ...)`.
    translations: Option<PathBuf>,
}

impl LibraryPlugin for FindMessages {
    fn files(&self) -> Vec<String> {
        vec!["**/*.tsx".into()]
    }

    fn transform(&self, module: &mut Module) -> anyhow::Result<()> {
        let Some(file) = &self.translations else {
            return Ok(());
        };
        // Read the bound input file and inline each translated literal directly into the source.
        let translations: Map<String, Value> = serde_json::from_str(&fs::read_to_string(file)?)?;
        for (message, translation) in translations {
            let call = format!("t({})", json!(message));
            module.code = module.code.replace(&call, &translation.to_string());
        }
        Ok(())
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
