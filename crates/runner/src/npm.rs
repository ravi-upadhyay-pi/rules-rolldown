//! Finds files inside npm packages by reading their `package.json`.

use crate::manifest::{Mode, NpmPackage, Platform, read_json};
use anyhow::{Context, Result};
use oxc_resolver::{ResolveError, ResolveOptions, Resolver};
use rolldown_common::PackageJson;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A module inside an npm package.
#[derive(Debug)]
pub struct NpmModule {
    pub path: PathBuf,
    /// Nearest `package.json`, which decides between ESM and CommonJS.
    pub package_json: Option<PathBuf>,
    /// The package's `sideEffects` verdict for this file.
    pub side_effects: Option<bool>,
}

#[derive(Debug)]
pub enum NpmTarget {
    Module(NpmModule),
    /// Disabled with `false` in the `browser` field.
    Ignored,
}

/// Node-style resolution with one condition set for `import` and one for `require`.
#[derive(Debug)]
pub struct NpmResolver {
    import: Resolver,
    require: Resolver,
}

impl NpmResolver {
    pub fn new(platform: Platform, mode: Mode) -> NpmResolver {
        let strings =
            |items: &[&str]| items.iter().map(|item| item.to_string()).collect::<Vec<_>>();
        let (condition, main_fields, alias_fields) = match platform {
            Platform::Browser => {
                ("browser", strings(&["browser", "module", "main"]), vec![strings(&["browser"])])
            }
            Platform::Node => ("node", strings(&["main", "module"]), vec![]),
        };
        let resolver = |kind: &str| {
            Resolver::new(ResolveOptions {
                alias_fields: alias_fields.clone(),
                condition_names: strings(&[kind, condition, mode.node_env(), "module", "default"]),
                extensions: strings(&[".js", ".mjs", ".cjs", ".json", ".ts", ".tsx", ".jsx"]),
                extension_alias: vec![(".js".into(), strings(&[".js", ".ts", ".tsx"]))],
                main_fields: main_fields.clone(),
                // Other packages are only reachable through declared deps.
                modules: vec![],
                symlinks: false,
                ..ResolveOptions::default()
            })
        };
        NpmResolver { import: resolver("import"), require: resolver("require") }
    }

    /// Resolves a relative, `#imports`, `browser`-mapped, or self-referencing specifier.
    pub fn resolve_from(
        &self,
        directory: &Path,
        specifier: &str,
        is_require: bool,
    ) -> Result<Option<NpmTarget>> {
        let resolver = if is_require { &self.require } else { &self.import };
        let resolution = match resolver.resolve(directory, specifier) {
            Ok(resolution) => resolution,
            Err(ResolveError::Ignored(_)) => return Ok(Some(NpmTarget::Ignored)),
            Err(ResolveError::NotFound(_)) => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("resolving `{specifier}` in {}", directory.display())
                });
            }
        };
        let path = resolution.path().to_path_buf();
        let package = resolution.package_json();
        let side_effects = package.and_then(|package| {
            let relative = path.strip_prefix(package.path.parent()?).ok()?;
            PackageJson::from_oxc_pkg_json(package)
                .check_side_effects_for(&relative.to_string_lossy())
        });
        let package_json = package.map(|package| package.path.to_path_buf());
        Ok(Some(NpmTarget::Module(NpmModule { path, package_json, side_effects })))
    }

    /// Resolves a package's public `subpath`: declared exports first, then `package.json`'s
    /// `exports`, then its `browser`/`module`/`main`.
    pub fn resolve_package(
        &self,
        root: &Path,
        package: &NpmPackage,
        subpath: &str,
        is_require: bool,
    ) -> Result<Option<NpmTarget>> {
        let directory = root.join(&package.directory);
        if let Some(file) = package.exports.get(subpath) {
            return self.resolve_from(&directory, &format!("./{file}"), is_require);
        }
        let manifest: Value = read_json(&directory.join("package.json"))?;
        match (&manifest["exports"], manifest["name"].as_str()) {
            (Value::Null, _) | (_, None) => self.resolve_from(&directory, subpath, is_require),
            (_, Some(name)) => {
                let specifier = format!("{name}{}", &subpath[1..]);
                self.resolve_from(&directory, &specifier, is_require)
            }
        }
    }

    /// Names of the packages that `package` expects its user to provide.
    pub fn peers(root: &Path, package: &NpmPackage) -> Result<Vec<String>> {
        let manifest: Value = read_json(&root.join(&package.directory).join("package.json"))?;
        let peers = manifest["peerDependencies"].as_object();
        Ok(peers.into_iter().flat_map(|peers| peers.keys().cloned()).collect())
    }
}
