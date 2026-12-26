// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Raw-source Rolldown dev server consuming raw sources for both `prebundle = True` and
//! `prebundle = False` libraries with `--once` smoke mode and live HTTP serving.

use crate::bundle::{generate_in_memory, BundleSettings};
use crate::manifest::OxcManifest;
use crate::registry::PluginRegistry;
use anyhow::{anyhow, Result};
use clap::Args;
use rolldown_common::Output;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Args, Debug, Clone)]
pub struct DevArgs {
    /// Path to `<name>_dev_manifest.json` containing raw sources for all libraries.
    #[arg(long)]
    pub manifest: PathBuf,
    /// HTTP bind port (0 selects an ephemeral port).
    #[arg(long, default_value_t = 4173)]
    pub port: u16,
    /// Rebundle automatically when watched source files change on disk.
    #[arg(long)]
    pub watch: bool,
    /// Perform a single raw-source dev build and exit (for smoke tests).
    #[arg(long)]
    pub once: bool,
}

pub async fn run_dev(args: &DevArgs, registry: &PluginRegistry) -> Result<()> {
    let cwd = env::current_dir()?;
    let manifest = OxcManifest::from_file(&args.manifest)?;
    let entry_name = manifest
        .label
        .rsplit(':')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("app");
    let mut assets = build_dev_assets(&cwd, &manifest, entry_name, registry).await?;
    if args.once {
        let names: Vec<&str> = assets.keys().map(String::as_str).collect();
        println!(
            "DEV READY {} [port={}, watch={}, outputs={}]",
            manifest.label,
            args.port,
            args.watch,
            names.join(",")
        );
        return Ok(());
    }

    let mut last_mtimes = snapshot_mtimes(&cwd, &manifest);
    let addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&addr)
        .map_err(|e| anyhow!("failed to bind dev server on {addr}: {e}"))?;
    let bound = listener.local_addr()?;
    println!(
        "Serving {} at http://{bound} (watch={})",
        manifest.label, args.watch
    );

    for incoming in listener.incoming() {
        let mut stream = incoming?;
        if args.watch {
            let current = snapshot_mtimes(&cwd, &manifest);
            if current != last_mtimes {
                match build_dev_assets(&cwd, &manifest, entry_name, registry).await {
                    Ok(rebuilt) => {
                        assets = rebuilt;
                        last_mtimes = current;
                    }
                    Err(err) => {
                        eprintln!("dev rebuild error: {err}");
                    }
                }
            }
        }
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        let req = String::from_utf8_lossy(&buf);
        let req_path = parse_http_path(&req);
        let key = if req_path.is_empty() || req_path == "/" {
            "index.html"
        } else {
            req_path.trim_start_matches('/')
        };
        if let Some(body) = assets.get(key) {
            let ct = content_type_for(key);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        } else {
            let body = b"Not Found\n";
            let header = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        }
    }
    Ok(())
}

async fn build_dev_assets(
    cwd: &Path,
    manifest: &OxcManifest,
    entry_name: &str,
    registry: &PluginRegistry,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let settings = BundleSettings {
        format: "esm".into(),
        minify: false,
        chunks: !manifest.entries.is_empty(),
        dir_output: true,
        sourcemap: true,
        dev_mode: true,
        external_deps: false,
        copy_static_files: false,
        build_mode: "dev".into(),
    };
    let output = generate_in_memory(cwd, manifest, &settings, entry_name, registry).await?;
    let mut files = BTreeMap::new();
    let mut entry_scripts = Vec::new();
    for item in &output.assets {
        if let Output::Chunk(c) = item {
            if c.is_entry {
                entry_scripts.push(c.filename.to_string());
            }
        }
        files.insert(
            item.filename().to_string(),
            item.content_as_bytes().to_vec(),
        );
    }
    if !files.contains_key("index.html") {
        entry_scripts.sort();
        let scripts: String = entry_scripts
            .iter()
            .map(|s| format!("    <script type=\"module\" src=\"./{s}\"></script>\n"))
            .collect();
        let html = format!(
            "<!doctype html>\n<html>\n  <head><meta charset=\"utf-8\"><title>{entry_name} (dev)</title></head>\n  <body>\n    <div id=\"root\"></div>\n{scripts}  </body>\n</html>\n"
        );
        files.insert("index.html".into(), html.into_bytes());
    }
    Ok(files)
}

fn snapshot_mtimes(cwd: &Path, manifest: &OxcManifest) -> BTreeMap<String, Option<SystemTime>> {
    manifest
        .files
        .iter()
        .map(|f| {
            let mtime = fs::metadata(cwd.join(&f.exec_path))
                .ok()
                .and_then(|m| m.modified().ok());
            (f.short_path.clone(), mtime)
        })
        .collect()
}

fn parse_http_path(request: &str) -> &str {
    let line = request.lines().next().unwrap_or("");
    let raw = line.split_whitespace().nth(1).unwrap_or("/");
    raw.split('?').next().unwrap_or("/")
}

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".mjs") || path.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".map") || path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    }
}
