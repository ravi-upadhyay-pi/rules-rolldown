// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Unified real-Rolldown CLI runner for `rules-rolldown`.
//!
//! Provides `bundle` (library prebundling and application bundling), `dev` (raw-source dev server),
//! `synthesize` (single-binary plugin CLI codegen), `test` (policy-enforcing test runner),
//! `npm-fetch` (hermetic offline npm source materialization), and `plugins` inspection.

pub mod bundle;
pub mod define_plugin;
pub mod dev;
pub mod manifest;
pub mod npm_fetch;
pub mod registry;
pub mod scope_jsx_plugin;
pub mod scoped_plugin;
pub mod synthesize;
pub mod test_runner;
pub mod workspace_plugin;

#[cfg(test)]
mod tests;

pub use registry::PluginRegistry;
pub use rules_rolldown_plugin::{Plugin, Pluginable};

use anyhow::Result;
use bundle::BundleSettings;
use clap::{Parser, Subcommand};
use dev::DevArgs;
use npm_fetch::NpmFetchArgs;
use std::path::PathBuf;
use synthesize::SynthesizeArgs;
use test_runner::TestArgs;
use tokio::runtime::Builder;

pub fn cli_main(registry: PluginRegistry) -> Result<()> {
    cli_main_from(std::env::args_os(), registry)
}

pub fn cli_main_from<I, T>(args: I, registry: PluginRegistry) -> Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let cli = Cli::parse_from(args);
    let rt = Builder::new_multi_thread().enable_all().build()?;
    match cli.command {
        Command::Bundle {
            manifest,
            out,
            settings,
        } => rt.block_on(bundle::bundle_to_output(
            &manifest, &out, &settings, &registry,
        )),
        Command::Dev(dev_args) => rt.block_on(dev::run_dev(&dev_args, &registry)),
        Command::Synthesize(synth_args) => {
            synthesize::write_synthesized_main(&synth_args.out_main, &synth_args.plugins)
        }
        Command::Test(test_args) => rt.block_on(test_runner::run_test(&test_args, &registry)),
        Command::NpmFetch(npm_args) => npm_fetch::run_npm_fetch(&npm_args),
        Command::Plugins => {
            println!("{}", registry.registered_ids().join(","));
            Ok(())
        }
    }
}

#[derive(Parser)]
#[command(name = "rolldown-runner")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Bundle a library prebundle (`--build-mode lib`) or application (`--build-mode bundle`).
    Bundle {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[command(flatten)]
        settings: BundleSettings,
    },
    /// Serve a raw-source dev bundle (or run `--once` smoke verification).
    Dev(DevArgs),
    /// Emit a single `main.rs` statically registering all plugin crates into one CLI binary.
    Synthesize(SynthesizeArgs),
    /// Enforce test environment policy and bundle/run test modules.
    Test(TestArgs),
    /// Materialize an npm package source for `rolldown_npm_lib`.
    NpmFetch(NpmFetchArgs),
    /// Print registered plugin IDs in this binary.
    Plugins,
}
