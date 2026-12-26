//! Bundle plugin that writes an `index.html` loading the bundle's entries and stylesheets.

use anyhow::{Context, ensure};
use rules_rolldown::plugin::rolldown::{HookGenerateBundleArgs, HookNoopReturn, HookUsage};
use rules_rolldown::plugin::{BundlePlugin, Output, OutputAsset, PluginContext, Registry};
use serde::Deserialize;
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Html {
    #[serde(default)]
    title: String,
    /// Page to add tags to; it must contain `</head>`.
    template: Option<PathBuf>,
}

/// Registers `plugin("html", title = "…")` and `plugin("html", inputs = {"template": "page.html"})`.
pub fn register(registry: &mut Registry) {
    registry.bundle::<Html, _>("html", |html, _| html);
}

impl BundlePlugin for Html {
    fn name(&self) -> Cow<'static, str> {
        "html".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::GenerateBundle
    }

    async fn generate_bundle(
        &self,
        _ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let page = match &self.template {
            Some(path) => {
                fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
            }
            None => default_page(&self.title),
        };
        ensure!(page.contains("</head>"), "the HTML template has no `</head>`");
        let tags: String = args.bundle.iter().map(tag).collect();
        args.bundle.push(Output::Asset(Arc::new(OutputAsset {
            names: vec![],
            original_file_names: vec![],
            filename: "index.html".into(),
            source: page.replacen("</head>", &format!("{tags}</head>"), 1).into(),
        })));
        Ok(())
    }
}

/// Module scripts are deferred, so they may sit in `<head>`.
fn tag(output: &Output) -> String {
    match output {
        Output::Chunk(chunk) if chunk.is_entry => {
            format!("<script type=\"module\" src=\"./{}\"></script>\n", chunk.filename)
        }
        Output::Asset(asset) if asset.filename.ends_with(".css") => {
            format!("<link rel=\"stylesheet\" href=\"./{}\">\n", asset.filename)
        }
        _ => String::new(),
    }
}

fn default_page(title: &str) -> String {
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n</head>\n<body>\n<div id=\"root\"></div>\n</body>\n</html>\n"
    )
}
