//! Dev server: links raw sources, rebuilds when they change, and reloads the page.

use crate::link::{files, link, static_files};
use crate::manifest::{Bundle, read_json};
use crate::plugin::Registry;
use crate::serve::serve;
use anyhow::{Context, Result};
use rolldown_common::Output;
use std::collections::{BTreeMap, BTreeSet};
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

/// Serves the bundle described by `spec` until interrupted.
///
/// Each request first checks for changed files. The spec is one of them, because a build that
/// regenerates a file may also move it.
pub fn dev(root: &Path, spec: &Path, registry: &Registry, host: &str, port: u16) -> Result<()> {
    let listener = TcpListener::bind((host, port))
        .with_context(|| format!("cannot listen on {host}:{port}"))?;
    let mut bundle: Bundle = read_json(spec)?;
    let mut served = build(root, &bundle, registry)?;
    let mut modified = modification_times(root, spec, &bundle);
    let mut version = 0;
    println!("Serving {} at http://{}", bundle.label, listener.local_addr()?);
    serve(&listener, |request| {
        if modification_times(root, spec, &bundle) != modified {
            let rebuilt = read_json(spec).and_then(|latest| {
                bundle = latest;
                build(root, &bundle, registry)
            });
            modified = modification_times(root, spec, &bundle);
            match rebuilt {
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
    let outputs = link(root, bundle, registry)?;
    let mut files = files(root, bundle, &outputs)?;
    let page = files.remove("index.html");
    let page = page.unwrap_or_else(|| default_page(&outputs, &bundle.label).into_bytes());
    let page = [page.as_slice(), RELOAD.as_bytes()].concat();
    files.insert("index.html".into(), page);
    Ok(files)
}

/// A page loading every entry, for bundles without an HTML plugin.
fn default_page(outputs: &[Output], title: &str) -> String {
    let tag = |output: &Output| match output {
        Output::Chunk(chunk) if chunk.is_entry && !chunk.filename.ends_with(".cjs") => {
            format!("<script type=\"module\" src=\"/{}\"></script>\n", chunk.filename)
        }
        Output::Asset(asset) if asset.filename.ends_with(".css") => {
            format!("<link rel=\"stylesheet\" href=\"/{}\">\n", asset.filename)
        }
        _ => String::new(),
    };
    let tags: String = outputs.iter().map(tag).collect();
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n<div id=\"root\"></div>\n{tags}"
    )
}

/// Files are identified by their real path, so replacing a symlink counts as a change.
type Modified = BTreeSet<(PathBuf, Option<SystemTime>)>;

fn modification_times(root: &Path, spec: &Path, bundle: &Bundle) -> Modified {
    let sources = bundle.libraries.iter().flat_map(|library| library.srcs.values());
    let static_files = static_files(root, bundle).unwrap_or_default().into_iter();
    sources
        .map(|file| root.join(file))
        .chain(static_files.map(|(_, file)| file))
        .chain([spec.to_path_buf()])
        .map(|file| {
            let modified = fs::metadata(&file).and_then(|metadata| metadata.modified());
            (fs::canonicalize(&file).unwrap_or(file), modified.ok())
        })
        .collect()
}
