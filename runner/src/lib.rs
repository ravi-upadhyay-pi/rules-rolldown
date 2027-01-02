//! Runner behind the `rules-rolldown` Weld rules.

pub mod check;
pub mod compile;
pub mod css;
pub mod dev;
mod engine;
pub mod link;
pub mod npm;
mod options;
mod plugins;
mod serve;
mod site;
mod styles;
mod stylesheets;
pub mod test_runner;
mod watch;

pub use library_graph::{manifest, output, resolve, spec, tsconfig};
pub use rolldown_plugin_api as plugin;

use crate::compile::Purpose;
use crate::dev::Address;
use crate::manifest::{Mode, VALIDATION_PASSED, write_file};
use crate::plugin::Registry;
use crate::spec::{read_bundle_spec, read_check_spec, read_library_spec};
use crate::test_runner::TestOptions;
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Checks a library's imports against its deps.
    Check {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Compiles a library's modules into a directory.
    Compile {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        mode: Mode,
        #[arg(long)]
        out: PathBuf,
    },
    /// Links a bundle into a directory.
    Bundle {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Serves a linked bundle.
    Serve {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        spec: Option<PathBuf>,
        #[command(flatten)]
        address: Address,
    },
    /// Serves a bundle from raw sources, and links it again on change.
    Dev {
        #[arg(long)]
        spec: PathBuf,
        #[command(flatten)]
        address: Address,
    },
    /// Runs linked test entries.
    Test {
        /// Directory written by `bundle`.
        #[arg(long)]
        bundle: PathBuf,
        /// Bundle spec used to discover entries when none are given on the command line.
        #[arg(long)]
        spec: Option<PathBuf>,
        #[command(flatten)]
        options: TestOptions,
    },
    /// Runs test entries from raw sources, and again on change.
    WatchTests {
        #[arg(long)]
        spec: PathBuf,
        #[command(flatten)]
        options: TestOptions,
    },
}

/// Runs the command line with the plugins added by `register`.
pub fn main(register: &[fn(&mut Registry) -> Result<()>]) -> ExitCode {
    let mut registry = Registry::default();
    let registered = register.iter().try_for_each(|register| register(&mut registry));
    match registered.and_then(|()| run(Cli::parse().command, &registry)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command, registry: &Registry) -> Result<()> {
    let root = env::current_dir()?;
    match command {
        Command::Check { spec, out } => {
            check::check(&root, read_check_spec(&spec)?, registry)?;
            write_file(&out, VALIDATION_PASSED)
        }
        Command::Compile { spec, mode, out } => {
            let library = read_library_spec(&spec)?;
            // Bundles with and without source maps use the same directory.
            let purpose = Purpose::Link { sourcemap: true };
            let compiled = compile::compile_library(&root, &library, mode, registry, purpose)?;
            compile::write_compiled(&compiled, &out)
        }
        Command::Bundle { spec, out } => {
            let bundle = read_bundle_spec(&spec)?;
            let outputs = link::link(&root, &bundle, registry)?.outputs;
            link::write(&root, &bundle, &outputs, &out)
        }
        Command::Serve { bundle, spec, address } => {
            let base = match spec {
                Some(spec) => spec::dev_base(&read_bundle_spec(&spec)?),
                None => address.base.clone(),
            };
            dev::serve_directory(&bundle, &Address { base, ..address })
        }
        Command::Dev { spec, address } => dev::dev(&root, &spec, registry, &address),
        Command::Test { bundle, spec, mut options } => {
            if options.entries.is_empty()
                && let Some(spec) = spec
            {
                options.entries = read_bundle_spec(&spec)?.entries.into_keys().collect();
            }
            test_runner::test(&bundle, &options)
        }
        Command::WatchTests { spec, options } => {
            test_runner::watch_tests(&root, &spec, registry, options)
        }
    }
}
