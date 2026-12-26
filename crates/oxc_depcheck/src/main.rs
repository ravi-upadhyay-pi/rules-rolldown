// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;

/// Metadata-only dependency and `exports` boundary checker for Rolldown targets.
#[derive(Debug, Parser)]
#[command(name = "oxc-depcheck")]
struct Args {
    /// Path to the JSON manifest describing direct `srcs`, `assets`, `deps`, `keep_deps`, and plugins.
    #[arg(long)]
    manifest: PathBuf,
    /// Output stamp file written only when all dependency checks pass.
    #[arg(long)]
    stamp: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();
    oxc_depcheck::run_from_manifest_file(&args.manifest, &args.stamp)
}
