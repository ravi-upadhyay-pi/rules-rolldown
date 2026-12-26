use rolldown_plugin::{BuildContext, PluginError, RolldownPlugin, TransformOutput};

#[derive(Debug, Default)]
pub struct OxcDefinePlugin;

impl OxcDefinePlugin {
    pub fn new() -> Self {
        Self
    }
}

impl RolldownPlugin for OxcDefinePlugin {
    fn name(&self) -> &str {
        "oxc-define"
    }

    fn transform(
        &self,
        id: &str,
        code: &str,
        ctx: &mut BuildContext,
    ) -> Result<Option<TransformOutput>, PluginError> {
        let is_dev = if ctx.mode == "dev" { "true" } else { "false" };
        let replaced = code
            .replace("__DEV__", is_dev)
            .replace("__MODE__", &format!("\"{}\"", ctx.mode));
        if replaced != code {
            ctx.note(format!("oxc-define replaced globals in {id}"));
            Ok(Some(TransformOutput { code: replaced }))
        } else {
            Ok(None)
        }
    }
}
