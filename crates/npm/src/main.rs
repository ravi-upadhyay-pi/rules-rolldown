use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use rolldown_npm::add::add;
use rolldown_npm::packages::Packages;
use rolldown_npm::registry::Registry;
use rolldown_npm::{digest, lockfile, store};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

/// Manages npm packages as build targets.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Adds packages and their dependencies to a store.
    Add {
        /// Packages such as `react`, `react@19`, or `@scope/name@^1.2`.
        #[arg(required = true)]
        packages: Vec<String>,
        #[command(flatten)]
        store: StoreArgs,
        /// Registry URL, or a directory of saved metadata.
        #[arg(long, default_value = "https://registry.npmjs.org")]
        registry: String,
    },
    /// Copies every package in a lockfile into a store.
    Sync {
        /// pnpm-lock.yaml or package-lock.json.
        #[arg(long)]
        lockfile: PathBuf,
        #[command(flatten)]
        store: StoreArgs,
    },
    /// Converts a lockfile for `npm.from_lockfile`, without creating a store.
    Lock {
        /// pnpm-lock.yaml or package-lock.json.
        lockfile: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Fails if `out` is outdated instead of writing it.
        #[arg(long)]
        check: bool,
    },
}

#[derive(Args)]
struct StoreArgs {
    /// Store directory.
    #[arg(long, default_value = "npm")]
    dir: PathBuf,
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<()> {
    // `bazel run` starts in its own directory and names the caller's here.
    if let Some(directory) = env::var_os("BUILD_WORKING_DIRECTORY") {
        env::set_current_dir(directory)?;
    }
    match command {
        Command::Add { packages: requests, store: StoreArgs { dir }, registry } => {
            let index = dir.join(store::INDEX);
            let mut packages =
                if index.exists() { Packages::read(&index)? } else { Packages::default() };
            let registry = Registry::new(&registry);
            let locate = |tarball: &str| match &registry {
                Registry::Http(_) => Ok(tarball.to_string()),
                Registry::Directory(directory) => local_url(&dir, &directory.join(tarball)),
            };
            add(&mut packages, &registry, &requests, &locate)?;
            // Compute SHA-256 and byte size for remote HTTP tarballs; local `file:` URLs are skipped.
            digest::populate(&mut packages, None, &digest::download)?;
            store::write(&dir, &store_label(&dir)?, &packages)
        }
        Command::Sync { lockfile, store: StoreArgs { dir } } => {
            let index = dir.join(store::INDEX);
            let existing = index.exists().then(|| Packages::read(&index)).transpose()?;
            let mut packages = lockfile::read(&lockfile)?;
            let base = lockfile.parent().unwrap_or(Path::new("")).to_path_buf();
            for package in packages.packages.values_mut() {
                if let Some(file) = package.url.strip_prefix("file:") {
                    package.url = local_url(&dir, &base.join(file))?;
                }
            }
            digest::populate(&mut packages, existing.as_ref(), &digest::download)?;
            store::write(&dir, &store_label(&dir)?, &packages)
        }
        Command::Lock { lockfile, out, check } => {
            let mut packages = lockfile::read(&lockfile)?;
            if !check {
                let existing = out.exists().then(|| Packages::read(&out)).transpose()?;
                digest::populate(&mut packages, existing.as_ref(), &digest::download)?;
                return fs::write(&out, packages.to_json()?)
                    .with_context(|| format!("writing {}", out.display()));
            }
            let current =
                fs::read_to_string(&out).with_context(|| format!("reading {}", out.display()))?;
            // `--check` runs inside offline test sandboxes, so carry over valid recorded digests
            // for packages whose URL and integrity hash still match the lockfile.
            if let Ok(existing) = serde_json::from_str::<Packages>(&current) {
                digest::reuse(&mut packages, &existing);
            }
            ensure!(
                current == packages.to_json()?,
                "{} is outdated; run `rolldown-npm lock {} --out {}`",
                out.display(),
                lockfile.display(),
                out.display()
            );
            Ok(())
        }
    }
}

/// The store's label, found by looking for the root of the enclosing workspace.
fn store_label(directory: &Path) -> Result<String> {
    let directory = env::current_dir()?.join(directory);
    let is_root =
        |path: &Path| path.join("MODULE.bazel").exists() || path.join(".buckconfig").exists();
    let root = directory.ancestors().skip(1).find(|path| is_root(path));
    let root = root.context("no MODULE.bazel or .buckconfig above the store")?;
    let parts = directory.strip_prefix(root)?.components();
    let parts = parts.filter(|part| *part != Component::CurDir);
    Ok(format!("//{}", parts.collect::<PathBuf>().display()))
}

/// A `file:` URL for a tarball kept inside the store.
fn local_url(store: &Path, tarball: &Path) -> Result<String> {
    fs::create_dir_all(store)?;
    let tarball = fs::canonicalize(tarball).with_context(|| tarball.display().to_string())?;
    let relative = tarball.strip_prefix(fs::canonicalize(store)?).ok();
    let relative = relative.context("local tarballs must be inside the store directory")?;
    Ok(format!("file:{}", relative.display()))
}
