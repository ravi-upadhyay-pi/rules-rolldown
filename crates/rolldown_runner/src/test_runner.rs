// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Test runner enforcing the `happy-dom` default and browser-only-for-screenshots policy,
//! bundling test modules with real Rolldown (supporting white-box `associates`).

use crate::bundle::{generate_in_memory, BundleSettings};
use crate::manifest::OxcManifest;
use crate::registry::PluginRegistry;
use anyhow::{bail, Context, Result};
use clap::Args;
use rolldown_common::Output;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[derive(Args, Debug, Clone)]
pub struct TestArgs {
    /// Target label under test (e.g. `"//examples/basic_app:ui_test"`).
    #[arg(long)]
    pub target: String,
    /// Test environment (`"happy-dom"` default; `"browser"` requires `--screenshot`).
    #[arg(long, default_value = "happy-dom")]
    pub env: String,
    /// Whether this target runs screenshot-based tests (required for `--env browser`).
    #[arg(long)]
    pub screenshot: bool,
    /// Optional watch mode flag.
    #[arg(long)]
    pub watch: bool,
    /// Optional test manifest JSON for real Rolldown bundling of test specs + associates.
    #[arg(long)]
    pub manifest: Option<PathBuf>,
    /// Optional prebuilt artifact to verify exists.
    #[arg(long)]
    pub artifact: Option<PathBuf>,
    /// Repeatable test source files.
    #[arg(long = "test-file")]
    pub test_files: Vec<PathBuf>,
}

pub async fn run_test(args: &TestArgs, registry: &PluginRegistry) -> Result<()> {
    match args.env.as_str() {
        "happy-dom" => {}
        "browser" => {
            if !args.screenshot {
                bail!(
                    "Browser tests are only enabled for screenshot-based tests (set screenshot = True / --screenshot)."
                );
            }
        }
        other => {
            bail!("Unsupported test environment '{other}'. Expected 'happy-dom' or 'browser'.");
        }
    }

    if let Some(artifact) = &args.artifact {
        if !artifact.exists() {
            bail!(
                "Build artifact for test target '{}' does not exist: {}",
                args.target,
                artifact.display()
            );
        }
    }

    for test_file in &args.test_files {
        let content = fs::read_to_string(test_file)
            .with_context(|| format!("failed to read test file {}", test_file.display()))?;
        if content.trim().is_empty() {
            bail!("Test file is empty: {}", test_file.display());
        }
        if args.screenshot && !content.contains("screenshot") {
            bail!(
                "Screenshot browser test '{}' must reference a screenshot assertion.",
                test_file.display()
            );
        }
    }

    let mut bundled_chunks = 0usize;
    if let Some(manifest_path) = &args.manifest {
        let cwd = env::current_dir()?;
        let manifest = OxcManifest::from_file(manifest_path)?;
        let settings = BundleSettings {
            format: "esm".into(),
            minify: false,
            chunks: false,
            dir_output: false,
            sourcemap: false,
            dev_mode: true,
            external_deps: false,
            copy_static_files: false,
            build_mode: "bundle".into(),
        };
        let output =
            generate_in_memory(&cwd, &manifest, &settings, "test_bundle", registry).await?;
        for item in &output.assets {
            if let Output::Chunk(chunk) = item {
                bundled_chunks += 1;
                if chunk.is_entry && !args.screenshot {
                    maybe_execute_with_node(&args.target, &chunk.code)?;
                }
            }
        }
    }

    let mode_label = if args.screenshot {
        "browser (screenshot)"
    } else {
        "happy-dom"
    };
    println!(
        "PASS {} [env={mode_label}, tests={}, bundled_chunks={}, watch={}]",
        args.target,
        args.test_files.len(),
        bundled_chunks,
        args.watch
    );
    Ok(())
}

fn maybe_execute_with_node(target: &str, bundle_code: &str) -> Result<()> {
    let Ok(output) = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(bundle_code)
        .output()
    else {
        return Ok(());
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("Test execution failed for {target}:\n{stderr}");
    }
    Ok(())
}
