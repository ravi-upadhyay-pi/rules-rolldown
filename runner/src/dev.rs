//! Dev server: links raw sources, rebuilds when they change, and reloads the page.

use crate::link::{Linked, files, link, static_files};
use crate::manifest::{Bundle, read_json};
use crate::plugin::Registry;
use crate::serve::serve;
use anyhow::{Context, Result};
use rolldown_common::Output;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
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
    let bundle: Bundle = read_json(spec)?;
    let served = build(root, &bundle, registry)?;
    let modified = modification_times(root, spec, &bundle);
    let version = 0;
    println!("Serving {} at http://{}", bundle.label, listener.local_addr()?);
    let state = Mutex::new((bundle, served, modified, version));
    serve(&listener, |request| {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        let (bundle, served, modified, version) = &mut *state;
        if modification_times(root, spec, bundle) != *modified {
            let rebuilt = read_json(spec).and_then(|latest| {
                *bundle = latest;
                build(root, bundle, registry)
            });
            *modified = modification_times(root, spec, bundle);
            match rebuilt {
                Ok(files) => {
                    *served = files;
                    *version += 1;
                }
                Err(error) => eprintln!("{error:#}"),
            }
        }
        match request.path.as_str() {
            "__version" => Some(format!("v{version}").into_bytes()),
            path => served.get(path).or_else(|| served.get(&index_of(path))).cloned(),
        }
    })
}

fn build(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Files> {
    let linked = link(root, bundle, registry)?;
    let mut files = files(root, bundle, &linked.outputs)?;
    files
        .entry("index.html".into())
        .or_insert_with(|| default_page(&linked, &bundle.label).into_bytes());
    let pages = files.iter_mut().filter(|(path, _)| path.ends_with(".html"));
    pages.for_each(|(_, page)| page.extend(RELOAD.as_bytes()));
    Ok(files)
}

/// The page of a directory.
fn index_of(path: &str) -> String {
    format!("{path}/index.html").trim_start_matches('/').replace("//", "/")
}

/// A page loading every entry, for bundles without an HTML plugin.
fn default_page(linked: &Linked, title: &str) -> String {
    let mut seen = BTreeSet::new();
    let links = linked.stylesheets.values().flatten().filter(|path| seen.insert(*path));
    let mut tags: String =
        links.map(|path| format!("<link rel=\"stylesheet\" href=\"/{path}\">\n")).collect();
    for output in &linked.outputs {
        if let Output::Chunk(chunk) = output
            && chunk.is_entry
            && !chunk.filename.ends_with(".cjs")
        {
            let path = &chunk.filename;
            tags.push_str(&format!("<script type=\"module\" src=\"/{path}\"></script>\n"));
        }
    }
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
