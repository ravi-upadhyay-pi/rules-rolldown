//! Bundle plugin that writes pages loading the bundle's entries and stylesheets.

use anyhow::{Context, Result, bail, ensure};
use rolldown_plugin_api::rolldown::{HookGenerateBundleArgs, HookNoopReturn, HookUsage};
use rolldown_plugin_api::{
    BundleContext, BundlePlugin, Output, OutputAsset, OutputChunk, OutputFormat, Registry,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
struct Html {
    /// URL of the directory that the bundle is served from, or `./` for URLs relative to the page.
    public_path: String,
    /// Output path to page.
    pages: BTreeMap<String, Page>,
    /// Output path to the file that a page is made from; it must contain `</head>`.
    #[serde(flatten)]
    templates: BTreeMap<String, PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    title: String,
    /// Output names of the entries to load; `None` loads all.
    entries: Option<Vec<String>>,
}

/// Registers the plugin behind `html_plugin`.
pub fn register(registry: &mut Registry) -> Result<()> {
    registry.bundle::<Html, _>("html", |html, _, _| html)
}

impl BundlePlugin for Html {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::GenerateBundle
    }

    async fn generate_bundle(
        &self,
        ctx: &BundleContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let is_module = match args.options.format {
            OutputFormat::Esm => true,
            OutputFormat::Iife => false,
            _ => bail!("browsers cannot load this `format`; use `esm` or `iife`"),
        };
        let pages: Vec<_> = self
            .pages
            .iter()
            .map(|(path, page)| {
                let content = self.render(ctx, path, page, args.bundle, is_module);
                Ok((path, content.with_context(|| path.clone())?))
            })
            .collect::<Result<_>>()?;
        args.bundle.extend(pages.into_iter().map(|(path, content)| {
            Output::Asset(Arc::new(OutputAsset {
                names: vec![],
                original_file_names: vec![],
                filename: path.as_str().into(),
                source: content.into(),
            }))
        }));
        Ok(())
    }
}

impl Html {
    fn render(
        &self,
        ctx: &BundleContext,
        path: &str,
        page: &Page,
        outputs: &[Output],
        is_module: bool,
    ) -> Result<String> {
        let html = match self.templates.get(path) {
            Some(file) => {
                fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?
            }
            None => default_page(&page.title),
        };
        ensure!(html.contains("</head>"), "the HTML template has no `</head>`");
        let entries = page.load(outputs)?;
        let stylesheets = unique(entries.iter().flat_map(|entry| ctx.stylesheets(&entry.name)));
        let preloads = static_imports(&entries, outputs);
        let scripts: Vec<&str> = entries.iter().map(|entry| entry.filename.as_str()).collect();
        let tags = self.render_tags(path, &stylesheets, &preloads, &scripts, is_module);
        Ok(html.replacen("</head>", &format!("{tags}</head>"), 1))
    }

    fn render_tags(
        &self,
        path: &str,
        stylesheets: &[String],
        preloads: &[String],
        scripts: &[&str],
        is_module: bool,
    ) -> String {
        let url = |file: &str| escape_html(&format!("{}{file}", self.base(path)));
        let mut tags = String::new();
        for file in stylesheets {
            tags.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\">\n", url(file)));
        }
        // Without these, browsers find each file only after loading the one that imports it.
        for file in preloads {
            tags.push_str(&format!("<link rel=\"modulepreload\" href=\"{}\">\n", url(file)));
        }
        // Both kinds of scripts run after the page is parsed, so they may sit in `<head>`.
        let kind = if is_module { "type=\"module\"" } else { "defer" };
        for script in scripts {
            tags.push_str(&format!("<script {kind} src=\"{}\"></script>\n", url(script)));
        }
        tags
    }

    /// What URLs on the page at `path` start with.
    fn base(&self, path: &str) -> String {
        let trimmed = self.public_path.trim_end_matches('/');
        let prefix = match path.matches('/').count() {
            0 => "./".into(),
            depth => "../".repeat(depth),
        };
        if trimmed == "." {
            return prefix;
        }
        if let Some(sub) = trimmed.strip_prefix("./") {
            return format!("{prefix}{sub}/");
        }
        format!("{trimmed}/")
    }
}

impl Page {
    /// The chunks of the entries to load.
    fn load<'a>(&self, outputs: &'a [Output]) -> Result<Vec<&'a OutputChunk>> {
        let all: Vec<&OutputChunk> = outputs
            .iter()
            .filter_map(|output| match output {
                Output::Chunk(chunk) if chunk.is_entry => Some(chunk.as_ref()),
                _ => None,
            })
            .collect();
        let Some(names) = &self.entries else {
            return Ok(all);
        };
        let find = |name: &String| {
            let entry = all.iter().find(|entry| entry.name == *name).copied();
            entry.with_context(|| format!("the bundle has no entry named `{name}`"))
        };
        names.iter().map(find).collect()
    }
}

/// Files that `entries` import, directly or not, without themselves.
fn static_imports(entries: &[&OutputChunk], outputs: &[Output]) -> Vec<String> {
    let mut found: Vec<String> = entries.iter().map(|entry| entry.filename.to_string()).collect();
    let mut position = 0;
    while position < found.len() {
        let chunk = outputs.iter().find_map(|output| match output {
            Output::Chunk(chunk) if chunk.filename == found[position] => Some(chunk),
            _ => None,
        });
        // Imports that are not chunks are external.
        let chunks: Vec<&str> = outputs
            .iter()
            .filter(|output| matches!(output, Output::Chunk(_)))
            .map(Output::filename)
            .collect();
        for import in chunk.into_iter().flat_map(|chunk| &chunk.imports) {
            if chunks.contains(&import.as_str())
                && !found.iter().any(|file| file == import.as_str())
            {
                found.push(import.to_string());
            }
        }
        position += 1;
    }
    found.split_off(entries.len())
}

fn unique(files: impl Iterator<Item = String>) -> Vec<String> {
    let mut unique = Vec::new();
    for file in files {
        if !unique.contains(&file) {
            unique.push(file);
        }
    }
    unique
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
    use super::{Html, default_page};
    use std::collections::BTreeMap;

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

    #[test]
    fn base_relative_subdir_uses_parent_prefixes_for_nested_pages() {
        // Arrange: an HTML plugin serving from a relative subdirectory.
        let html = |public_path: &str| Html {
            public_path: public_path.into(),
            pages: BTreeMap::new(),
            templates: BTreeMap::new(),
        };

        // Act: compute base URLs for root and nested pages.
        let cases = [
            (html("./").base("index.html"), "./"),
            (html("./").base("admin/index.html"), "../"),
            (html("./sub/").base("index.html"), "./sub/"),
            (html("./sub/").base("admin/index.html"), "../sub/"),
            (html("./sub/v2").base("a/b/index.html"), "../../sub/v2/"),
            (html("/").base("admin/index.html"), "/"),
            (html("/static/").base("admin/index.html"), "/static/"),
        ];

        // Assert: relative public paths account for page nesting depth.
        for (actual, expected) in cases {
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn render_tags_url_with_special_chars_escapes_href_and_src() {
        // Arrange: a public path and asset filenames containing `&` and `"`.
        let html = Html {
            public_path: "https://cdn.example/app?a=1&b=\"2\"".into(),
            pages: BTreeMap::new(),
            templates: BTreeMap::new(),
        };

        // Act: render stylesheet, preload, and script tags.
        let tags = html.render_tags(
            "index.html",
            &["app&\"1\".css".into()],
            &["chunk&\"1\".mjs".into()],
            &["app&\"1\".mjs"],
            true,
        );

        // Assert: every attribute URL escapes HTML characters.
        assert!(
            tags.contains(
                "<link rel=\"stylesheet\" href=\"https://cdn.example/app?a=1&amp;b=&quot;2&quot;/app&amp;&quot;1&quot;.css\">"
            ),
            "{tags}"
        );
        assert!(
            tags.contains(
                "<link rel=\"modulepreload\" href=\"https://cdn.example/app?a=1&amp;b=&quot;2&quot;/chunk&amp;&quot;1&quot;.mjs\">"
            ),
            "{tags}"
        );
        assert!(
            tags.contains(
                "<script type=\"module\" src=\"https://cdn.example/app?a=1&amp;b=&quot;2&quot;/app&amp;&quot;1&quot;.mjs\"></script>"
            ),
            "{tags}"
        );
    }
}
