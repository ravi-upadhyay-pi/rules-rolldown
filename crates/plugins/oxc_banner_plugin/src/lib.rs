// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Real Rolldown `render_chunk` plugin stamping a configurable banner onto emitted JS chunks.

use rules_rolldown_plugin::{
    HookRenderChunkArgs, HookRenderChunkOutput, HookRenderChunkReturn, HookUsage, Plugin,
    RolldownPluginContext,
};
use serde::Deserialize;
use std::borrow::Cow;

const DEFAULT_BANNER: &str = "// Built by rules-rolldown";

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OxcBannerPlugin {
    /// Custom banner comment prepended to each rendered chunk.
    pub banner: String,
}

impl OxcBannerPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_banner(banner: impl Into<String>) -> Self {
        Self {
            banner: banner.into(),
        }
    }

    fn effective_banner(&self) -> &str {
        if self.banner.trim().is_empty() {
            DEFAULT_BANNER
        } else {
            self.banner.trim_end_matches('\n')
        }
    }
}

impl Plugin for OxcBannerPlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("oxc:banner")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::RenderChunk
    }

    async fn render_chunk(
        &self,
        _ctx: &RolldownPluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        let banner = self.effective_banner();
        Ok(Some(HookRenderChunkOutput {
            code: format!("{banner}\n{}", args.code),
            map: Default::default(),
        }))
    }
}
