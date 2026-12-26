use rolldown_plugin::{BuildContext, PluginError, RolldownPlugin, TransformOutput};

#[derive(Debug, Default)]
pub struct OxcBannerPlugin;

impl OxcBannerPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl RolldownPlugin for OxcBannerPlugin {
    fn name(&self) -> &str {
        "oxc-banner"
    }

    fn render_chunk(
        &self,
        chunk_name: &str,
        code: &str,
        ctx: &mut BuildContext,
    ) -> Result<Option<TransformOutput>, PluginError> {
        ctx.note(format!("oxc-banner stamped {chunk_name}"));
        let banner = format!(
            "// Built by rules-rolldown (target: {}, mode: {}, chunk: {chunk_name})\n",
            ctx.target, ctx.mode
        );
        Ok(Some(TransformOutput {
            code: format!("{banner}{code}"),
        }))
    }
}
