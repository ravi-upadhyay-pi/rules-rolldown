// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Real Rolldown HTML emitter plugin (`dir_output = True`).
//!
//! Scans emitted entry chunks and stylesheets in `generate_bundle` and emits an HTML document
//! (default `index.html`) linking them with `<script type="module">` and `<link rel="stylesheet">`.

use anyhow::Context;
use rules_rolldown_plugin::{
    HookGenerateBundleArgs, HookNoopReturn, HookUsage, Output, OutputAsset, Plugin,
    RolldownPluginContext,
};
use serde::Deserialize;
use std::borrow::Cow;
use std::fs;
use std::sync::Arc;

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HtmlPlugin {
    /// Document `<title>` when synthesizing a default HTML shell.
    pub title: String,
    /// Output HTML filename inside the bundle directory (default `"index.html"`).
    pub filename: String,
    /// Optional HTML template file path to inject `<link>` and `<script>` tags into.
    pub template: String,
}

impl HtmlPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn output_filename(&self) -> &str {
        if self.filename.trim().is_empty() {
            "index.html"
        } else {
            self.filename.trim()
        }
    }

    fn effective_title(&self) -> &str {
        if self.title.trim().is_empty() {
            "rules-rolldown"
        } else {
            self.title.trim()
        }
    }
}

impl Plugin for HtmlPlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("oxc:html")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::GenerateBundle
    }

    async fn generate_bundle(
        &self,
        _ctx: &RolldownPluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let mut entry_scripts: Vec<String> = Vec::new();
        let mut stylesheets: Vec<String> = Vec::new();
        for item in args.bundle.iter() {
            match item {
                Output::Chunk(chunk) if chunk.is_entry => {
                    entry_scripts.push(chunk.filename.to_string());
                }
                Output::Asset(asset) if asset.filename.ends_with(".css") => {
                    stylesheets.push(asset.filename.to_string());
                }
                _ => {}
            }
        }
        entry_scripts.sort();
        stylesheets.sort();

        let style_tags: String = stylesheets
            .iter()
            .map(|href| format!("    <link rel=\"stylesheet\" href=\"./{href}\">\n"))
            .collect();
        let script_tags: String = entry_scripts
            .iter()
            .map(|src| format!("    <script type=\"module\" src=\"./{src}\"></script>\n"))
            .collect();

        let html = if !self.template.trim().is_empty() {
            let raw = fs::read_to_string(&self.template).with_context(|| {
                format!("oxc:html: failed to read template '{}'", self.template)
            })?;
            inject_into_template(&raw, &style_tags, &script_tags)
        } else {
            format!(
                "<!doctype html>\n<html>\n  <head>\n    <meta charset=\"utf-8\">\n    <title>{}</title>\n{style_tags}  </head>\n  <body>\n    <div id=\"root\"></div>\n{script_tags}  </body>\n</html>\n",
                escape_html(self.effective_title()),
            )
        };

        let out_name = self.output_filename().to_string();
        args.bundle.push(Output::Asset(Arc::new(OutputAsset {
            filename: out_name.clone().into(),
            names: vec![out_name],
            original_file_names: Vec::new(),
            source: html.into(),
        })));
        Ok(())
    }
}

fn inject_into_template(template: &str, style_tags: &str, script_tags: &str) -> String {
    let with_styles = if style_tags.is_empty() {
        template.to_string()
    } else if let Some(idx) = template.find("</head>") {
        format!("{}{style_tags}{}", &template[..idx], &template[idx..])
    } else {
        format!("{style_tags}{template}")
    };
    if script_tags.is_empty() {
        return with_styles;
    }
    if let Some(idx) = with_styles.find("</body>") {
        format!(
            "{}{script_tags}{}",
            &with_styles[..idx],
            &with_styles[idx..]
        )
    } else {
        format!("{with_styles}\n{script_tags}")
    }
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    #[test]
    fn inject_into_template_insertsStylesAndScriptsBeforeClosingTags() {
        let tpl = "<!doctype html><html><head><title>App</title></head><body><div id=\"app\"></div></body></html>";
        let out = inject_into_template(
            tpl,
            "    <link rel=\"stylesheet\" href=\"./app.css\">\n",
            "    <script type=\"module\" src=\"./app.mjs\"></script>\n",
        );

        assert!(out.contains("<link rel=\"stylesheet\" href=\"./app.css\">\n</head>"));
        assert!(out.contains("<script type=\"module\" src=\"./app.mjs\"></script>\n</body>"));
    }
}
