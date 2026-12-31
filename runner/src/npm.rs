//! Finds files inside npm packages by reading their `package.json`.

use crate::manifest::{Mode, NpmPackage, Platform, read_json};
use anyhow::{Context, Result};
use oxc_resolver::{ResolveError, ResolveOptions, Resolver};
use rolldown_common::PackageJson;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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
    root: PathBuf,
    /// `package.json` files are read on first use, as most packages may never be imported.
    packages: Vec<(NpmPackage, OnceLock<Manifest>)>,
}

/// What every import of a package needs from its `package.json`.
#[derive(Debug)]
struct Manifest {
    /// The name it exports itself under, if it has both a name and `exports`.
    self_reference: Option<String>,
    peers: Vec<String>,
}

impl Manifest {
    fn read(directory: &Path) -> Result<Manifest> {
        let manifest: Value = read_json(&directory.join("package.json"))?;
        let name = manifest["name"].as_str().filter(|name| !name.is_empty());
        let peers = manifest["peerDependencies"].as_object();
        Ok(Manifest {
            self_reference: name.filter(|_| !manifest["exports"].is_null()).map(str::to_string),
            peers: peers.into_iter().flat_map(|peers| peers.keys().cloned()).collect(),
        })
    }
}

impl NpmResolver {
    /// Other methods take positions in `packages`, whose directories are relative to `root`.
    pub fn new(
        root: &Path,
        packages: &[NpmPackage],
        platform: Platform,
        mode: Mode,
    ) -> NpmResolver {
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
        NpmResolver {
            import: resolver("import"),
            require: resolver("require"),
            root: root.to_path_buf(),
            packages: packages.iter().map(|package| (package.clone(), OnceLock::new())).collect(),
        }
    }

    fn manifest(&self, package: usize) -> Result<&Manifest> {
        let (package, manifest) = &self.packages[package];
        if let Some(manifest) = manifest.get() {
            return Ok(manifest);
        }
        let read = Manifest::read(&self.root.join(&package.directory))?;
        Ok(manifest.get_or_init(|| read))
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
        package: usize,
        subpath: &str,
        is_require: bool,
    ) -> Result<Option<NpmTarget>> {
        let NpmPackage { directory, exports, .. } = &self.packages[package].0;
        let specifier = match exports.get(subpath) {
            Some(file) => format!("./{file}"),
            None => match &self.manifest(package)?.self_reference {
                Some(name) => format!("{name}{}", &subpath[1..]),
                None => subpath.to_string(),
            },
        };
        self.resolve_from(&self.root.join(directory), &specifier, is_require)
    }

    /// Names of the packages that `package` expects its user to provide.
    pub fn peers(&self, package: usize) -> Result<&[String]> {
        Ok(&self.manifest(package)?.peers)
    }
}
