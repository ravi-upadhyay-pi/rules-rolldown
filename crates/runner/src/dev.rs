//! Dev server: links raw sources, rebuilds when they change, and reloads the page.

use crate::link::link;
use crate::manifest::Bundle;
use crate::plugin::Registry;
use crate::serve::serve;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Output path to content.
type Files = BTreeMap<String, Vec<u8>>;

const RELOAD: &str = r#"<script type="module">
let version;
setInterval(async () => {
  const latest = await (await fetch("/__version")).text();
  if (version && version !== latest) location.reload();
  version = latest;
}, 1000);
</script>
"#;

/// Serves `bundle` until interrupted. Each request first rebuilds if a source file changed.
pub fn dev(root: &Path, bundle: &Bundle, registry: &Registry, port: u16) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("port {port} is not available"))?;
    let mut served = build(root, bundle, registry)?;
    let mut modified = modification_times(root, bundle);
    let mut version = 0;
    println!("Serving {} at http://{}", bundle.label, listener.local_addr()?);
    serve(&listener, |request| {
        let latest = modification_times(root, bundle);
        if latest != modified {
            modified = latest;
            match build(root, bundle, registry) {
                Ok(files) => {
                    served = files;
                    version += 1;
                }
                Err(error) => eprintln!("{error:#}"),
            }
        }
        match request.path.as_str() {
            "__version" => Some(format!("v{version}").into_bytes()),
            "" => served.get("index.html").cloned(),
            path => served.get(path).cloned(),
        }
    })
}

fn build(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Files> {
    let outputs = link(root, bundle, registry)?.into_iter();
    let mut files: Files = outputs
        .map(|output| (output.filename().to_string(), output.content_as_bytes().to_vec()))
        .collect();
    for (path, file) in &bundle.static_files {
        files.insert(path.clone(), fs::read(root.join(file))?);
    }
    let page = files.remove("index.html");
    let page = page.unwrap_or_else(|| default_page(&files, &bundle.label).into_bytes());
    let page = [page.as_slice(), RELOAD.as_bytes()].concat();
    files.insert("index.html".into(), page);
    Ok(files)
}

/// A page loading every entry, for bundles without an HTML plugin.
fn default_page(files: &Files, title: &str) -> String {
    let tag = |path: &String| match path.rsplit_once('.') {
        Some((_, "css")) => format!("<link rel=\"stylesheet\" href=\"/{path}\">\n"),
        Some((name, "mjs" | "js")) if !name.starts_with("chunk-") => {
            format!("<script type=\"module\" src=\"/{path}\"></script>\n")
        }
        _ => String::new(),
    };
    let tags: String = files.keys().map(tag).collect();
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n<div id=\"root\"></div>\n{tags}"
    )
}

fn modification_times(root: &Path, bundle: &Bundle) -> BTreeMap<PathBuf, Option<SystemTime>> {
    let sources = bundle.libraries.iter().flat_map(|library| library.srcs.values());
    sources
        .chain(bundle.static_files.values())
        .map(|file| {
            let modified = fs::metadata(root.join(file)).and_then(|metadata| metadata.modified());
            (file.clone(), modified.ok())
        })
        .collect()
}
