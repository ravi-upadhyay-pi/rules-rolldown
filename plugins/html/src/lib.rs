//! Bundle plugin that writes an `index.html` loading the bundle's entries and stylesheets.

use anyhow::{Context, Result, bail, ensure};
use rolldown_plugin_api::rolldown::{HookGenerateBundleArgs, HookNoopReturn, HookUsage};
use rolldown_plugin_api::{BundleContext, BundlePlugin, Output, OutputAsset, Registry};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Html {
    title: String,
    /// URL of the directory that the bundle is served from.
    public_path: String,
    /// Output names of the entries to load; `None` loads all.
    entries: Option<Vec<String>>,
    /// Page to add tags to; it must contain `</head>`.
    template: Option<PathBuf>,
}

/// Registers the plugin behind `html_plugin`.
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.bundle::<Html, _>("html", |html, _, _| html)
}

impl Html {
    /// Tags for the entries to load and their stylesheets, which share their names.
    fn tags(&self, outputs: &[Output]) -> Result<String> {
        let base = self.public_path.trim_end_matches('/');
        let is_loaded = |name: &str| {
            self.entries.as_ref().is_none_or(|entries| entries.iter().any(|entry| entry == name))
        };
        let is_entry = |entry: &String| {
            outputs.iter().any(|output| matches!(output, Output::Chunk(chunk) if chunk.is_entry && chunk.name == *entry))
        };
        if let Some(unknown) = self.entries.iter().flatten().find(|entry| !is_entry(entry)) {
            bail!("the bundle has no entry named `{unknown}`");
        }
        let tag = |output: &Output| match output {
            // Module scripts are deferred, so they may sit in `<head>`.
            Output::Chunk(chunk) if chunk.is_entry && is_loaded(&chunk.name) => {
                format!("<script type=\"module\" src=\"{base}/{}\"></script>\n", chunk.filename)
            }
            Output::Asset(asset) if asset.filename.strip_suffix(".css").is_some_and(is_loaded) => {
                format!("<link rel=\"stylesheet\" href=\"{base}/{}\">\n", asset.filename)
            }
            _ => String::new(),
        };
        Ok(outputs.iter().map(tag).collect())
    }
}

impl BundlePlugin for Html {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::GenerateBundle
    }

    async fn generate_bundle(
        &self,
        _ctx: &BundleContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let page = match &self.template {
            Some(path) => {
                fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
            }
            None => default_page(&self.title),
        };
        ensure!(page.contains("</head>"), "the HTML template has no `</head>`");
        let tags = self.tags(args.bundle)?;
        args.bundle.push(Output::Asset(Arc::new(OutputAsset {
            names: vec![],
            original_file_names: vec![],
            filename: "index.html".into(),
            source: page.replacen("</head>", &format!("{tags}</head>"), 1).into(),
        })));
        Ok(())
    }
}

fn default_page(title: &str) -> String {
    let title = escape_html(title);
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n</head>\n<body>\n<div id=\"root\"></div>\n</body>\n</html>\n"
    )
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::default_page;

    #[test]
    fn default_page_html_characters_escapes_title() {
        // Arrange: a title containing every HTML-significant character.
        let title = "A & B <script>\"x\" 'y'</script>";

        // Act: build the default page.
        let html = default_page(title);

        // Assert: the title is escaped so it cannot close the tag or inject markup.
        assert!(
            html.contains(
                "<title>A &amp; B &lt;script&gt;&quot;x&quot; &#39;y&#39;&lt;/script&gt;</title>"
            ),
            "{html}"
        );
    }
}
