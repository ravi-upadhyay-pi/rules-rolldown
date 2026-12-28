//! Runner behind the `rules-rolldown` Bazel and Buck2 rules.

pub mod check;
pub mod compile;
pub mod css;
pub mod dev;
pub mod link;
pub mod npm;
pub mod plugin;
mod serve;
pub mod tarball;
pub mod test_runner;
pub mod typecheck;

pub use library_graph::{manifest, resolve};

use crate::manifest::{Bundle, CheckSpec, Library, Mode, read_json, write_file};
use crate::plugin::Registry;
use crate::test_runner::TestArgs;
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
        #[arg(long, value_enum)]
        mode: Mode,
        #[arg(long)]
        out: PathBuf,
    },
    /// Reports type errors in a library.
    Typecheck {
        #[arg(long)]
        spec: PathBuf,
        /// The tsrs executable.
        #[arg(long)]
        tsrs: PathBuf,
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
    /// Serves a bundle from raw sources and reloads on change.
    Dev {
        #[arg(long)]
        spec: PathBuf,
        /// Address to listen on; `0.0.0.0` accepts connections from other machines.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 4173, overrides_with = "port")]
        port: u16,
    },
    /// Runs linked test entries.
    Test(TestArgs),
    /// Verifies and unpacks an npm tarball.
    NpmUnpack {
        #[arg(long)]
        tarball: PathBuf,
        #[arg(long)]
        integrity: String,
        #[arg(long)]
        out: PathBuf,
    },
}

/// Runs the command line with the plugins added by `register`.
pub fn main(register: &[fn(&mut Registry)]) -> ExitCode {
    let mut registry = Registry::default();
    for register in register {
        register(&mut registry);
    }
    match run(Cli::parse().command, &registry) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Buck2 reads this as a passing validation; Bazel only needs the file to exist.
const VALIDATION_PASSED: &str = r#"{"version": 1, "data": {"status": "success"}}"#;

fn run(command: Command, registry: &Registry) -> Result<()> {
    let root = env::current_dir()?;
    match command {
        Command::Check { spec, out } => {
            check::check(&root, read_json::<CheckSpec>(&spec)?, registry)?;
            write_file(&out, VALIDATION_PASSED)
        }
        Command::Compile { spec, mode, out } => {
            let library: Library = read_json(&spec)?;
            let compiled = compile::compile_library(&root, &library, mode, registry)?;
            compile::write_compiled(&compiled, &out)
        }
        Command::Typecheck { spec, tsrs, out } => {
            typecheck::typecheck(&root, read_json(&spec)?, &tsrs)?;
            write_file(&out, VALIDATION_PASSED)
        }
        Command::Bundle { spec, out } => {
            let bundle: Bundle = read_json(&spec)?;
            let outputs = link::link(&root, &bundle, registry)?;
            link::write(&root, &bundle, &outputs, &out)
        }
        Command::Dev { spec, host, port } => dev::dev(&root, &spec, registry, &host, port),
        Command::Test(args) => test_runner::test(&args),
        Command::NpmUnpack { tarball, integrity, out } => {
            tarball::unpack(&tarball, &integrity, &out)
        }
    }
}
