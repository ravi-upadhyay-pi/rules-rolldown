// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Hermetic offline source materialization for `rolldown_npm_lib`.

use anyhow::{bail, Context, Result};
use clap::Args;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

#[derive(Args, Debug, Clone)]
pub struct NpmFetchArgs {
    #[arg(long)]
    pub package: String,
    #[arg(long)]
    pub version: String,
    #[arg(long, default_value = "https://registry.npmjs.org")]
    pub registry: String,
    #[arg(long = "source-file")]
    pub source_file: Option<PathBuf>,
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long)]
    pub manifest: PathBuf,
}

#[derive(Serialize)]
struct NpmManifest<'a> {
    package: &'a str,
    version: &'a str,
    tarball_url: String,
    materialized: String,
}

/// Materializes an npm package source file and JSON manifest for `rolldown_npm_lib`.
pub fn run_npm_fetch(args: &NpmFetchArgs) -> Result<()> {
    let pkg_leaf = args.package.rsplit('/').next().unwrap_or(&args.package);
    let tarball_url = format!(
        "{}/{}/-/{}-{}.tgz",
        args.registry.trim_end_matches('/'),
        args.package,
        pkg_leaf,
        args.version
    );
    let content = match &args.source_file {
        Some(path) => fs::read_to_string(path)
            .with_context(|| format!("failed to read npm source file {}", path.display()))?,
        None => bail!("Offline npm-fetch requires --source-file (tarball URL: {tarball_url})."),
    };
    if let Some(parent) = args.out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(&args.out, content).with_context(|| {
        format!(
            "failed to write materialized npm source {}",
            args.out.display()
        )
    })?;

    let manifest = NpmManifest {
        package: &args.package,
        version: &args.version,
        tarball_url,
        materialized: args.out.to_string_lossy().into_owned(),
    };
    if let Some(parent) = args.manifest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(
        &args.manifest,
        format!("{}\n", serde_json::to_string_pretty(&manifest)?),
    )
    .with_context(|| format!("failed to write npm manifest {}", args.manifest.display()))?;
    Ok(())
}
