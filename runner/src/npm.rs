//! Finds files inside npm packages by reading their `package.json`.

use crate::manifest::{Mode, NpmPackage, Platform, read_json};
use crate::resolve::{is_contained_in_package, is_safe_package_subpath, normalize_path};
use anyhow::{Context, Result, bail, ensure};
use oxc_resolver::{
    FileMetadata, FileSystem, ResolveError, ResolveOptions, Resolver, ResolverGeneric,
};
use rolldown_common::PackageJson;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::{fs, io};

const VIRTUAL_DEPS: &str = "/__rr_deps__";
const SELF_PACKAGE: &str = "__rr_self__";
const EXTENSIONS: [&str; 7] = [".js", ".mjs", ".cjs", ".json", ".ts", ".tsx", ".jsx"];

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
    /// A Node.js builtin module reached through `#imports` or `browser`.
    Builtin(String),
}

/// Node-style resolution with one condition set for `import` and one for `require`.
#[derive(Debug)]
pub struct NpmResolver {
    import: Resolver,
    require: Resolver,
    root: PathBuf,
    platform: Platform,
    mode: Mode,
    allow_node_builtins: bool,
    package_ids: HashMap<String, usize>,
    /// `package.json` files and per-package resolvers are created on first use.
    packages: Vec<PackageState>,
}

#[derive(Debug)]
struct PackageState {
    package: NpmPackage,
    manifest: OnceLock<Manifest>,
    deps: OnceLock<ScopedResolvers>,
    self_exports: OnceLock<ScopedResolvers>,
}

#[derive(Debug)]
struct ScopedResolvers {
    import: ResolverGeneric<ScopedFs>,
    require: ResolverGeneric<ScopedFs>,
    fs: ScopedFs,
}

#[derive(Debug)]
struct Mount {
    index: usize,
    root: PathBuf,
    exports: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct ScopedFs {
    mounts: Arc<HashMap<String, Mount>>,
    platform: Platform,
}

enum VirtualPath<'a> {
    Native,
    VirtualDir,
    Missing,
    Mounted(&'a Mount, PathBuf, bool),
}

impl ScopedFs {
    fn new(mounts: HashMap<String, Mount>, platform: Platform) -> ScopedFs {
        ScopedFs { mounts: Arc::new(mounts), platform }
    }

    fn split_virtual(&self, path: &Path) -> VirtualPath<'_> {
        let Ok(rest) = path.strip_prefix(VIRTUAL_DEPS) else {
            return VirtualPath::Native;
        };
        let mut parts = Vec::new();
        for component in rest.components() {
            match component {
                Component::Normal(part) => parts.push(part),
                Component::CurDir => {}
                _ => return VirtualPath::Missing,
            }
        }
        if parts.is_empty() {
            return VirtualPath::VirtualDir;
        }
        let first = parts[0].to_string_lossy();
        let (key, tail) = if first.starts_with('@') {
            if parts.len() == 1 {
                let prefix = format!("{first}/");
                let has_scope = self.mounts.keys().any(|name| name.starts_with(&prefix));
                return if has_scope { VirtualPath::VirtualDir } else { VirtualPath::Missing };
            }
            (format!("{first}/{}", parts[1].to_string_lossy()), &parts[2..])
        } else {
            (first.into_owned(), &parts[1..])
        };
        let Some(mount) = self.mounts.get(&key) else {
            return VirtualPath::Missing;
        };
        let mut mapped = mount.root.clone();
        for part in tail {
            mapped.push(part);
        }
        let is_root_manifest =
            tail.len() == 1 && tail[0] == "package.json" && !mount.exports.is_empty();
        VirtualPath::Mounted(mount, mapped, is_root_manifest)
    }

    fn unmount(&self, path: &Path) -> Option<(usize, &Path, PathBuf)> {
        match self.split_virtual(path) {
            VirtualPath::Mounted(mount, mapped, _) => Some((mount.index, &mount.root, mapped)),
            _ => None,
        }
    }
}

fn main_fields(platform: Platform) -> &'static [&'static str] {
    match platform {
        Platform::Browser => &["browser", "module", "main"],
        Platform::Node => &["main", "module"],
        Platform::Neutral => &["module", "main"],
    }
}

fn pick_main(root: &Path, object: &Map<String, Value>, platform: Platform) -> Option<String> {
    let exists = |target: &str| {
        root.join(target).exists()
            || EXTENSIONS.iter().any(|ext| root.join(format!("{target}{ext}")).is_file())
    };
    for field in main_fields(platform) {
        if let Some(value) = object.get(*field).and_then(Value::as_str) {
            let trimmed = value.strip_prefix("./").unwrap_or(value);
            if !matches!(trimmed, "" | ".") && is_safe_package_subpath(trimmed) && exists(trimmed) {
                return Some(format!("./{trimmed}"));
            }
        }
    }
    EXTENSIONS
        .iter()
        .map(|ext| format!("index{ext}"))
        .find(|name| root.join(name).is_file())
        .map(|name| format!("./{name}"))
}

fn read_manifest(path: &Path, mount: &Mount, platform: Platform) -> io::Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    let mut manifest: Value = serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let object = manifest.as_object_mut().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "package.json must be an object")
    })?;
    let (mut merged, has_manifest_exports) = match object.remove("exports") {
        Some(Value::Object(map))
            if map.keys().all(|key| key.starts_with('.') || key.starts_with('#')) =>
        {
            (map, true)
        }
        None | Some(Value::Null) => (Map::new(), false),
        Some(other) => (Map::from_iter([(".".into(), other)]), true),
    };
    for (subpath, file) in &mount.exports {
        if !is_safe_package_subpath(file) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("export `{subpath}` points outside package at `{file}`"),
            ));
        }
        merged.insert(subpath.clone(), Value::String(format!("./{file}")));
    }
    if !has_manifest_exports {
        if !merged.contains_key(".")
            && let Some(main) = pick_main(&mount.root, object, platform)
        {
            merged.insert(".".into(), Value::String(main));
        }
        merged.entry("./*").or_insert_with(|| Value::String("./*".into()));
    }
    object.insert("exports".into(), Value::Object(merged));
    serde_json::to_vec(&manifest).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn to_file_metadata(metadata: fs::Metadata) -> FileMetadata {
    FileMetadata::new(metadata.is_file(), metadata.is_dir(), metadata.file_type().is_symlink())
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, path.display().to_string())
}

impl FileSystem for ScopedFs {
    fn new(_yarn_pnp: bool) -> Self {
        ScopedFs::new(HashMap::new(), Platform::Neutral)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.split_virtual(path) {
            VirtualPath::Native => fs::read(path),
            VirtualPath::Mounted(mount, mapped, true) => {
                read_manifest(&mapped, mount, self.platform)
            }
            VirtualPath::Mounted(_, mapped, false) => fs::read(mapped),
            VirtualPath::VirtualDir | VirtualPath::Missing => Err(not_found(path)),
        }
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        match self.split_virtual(path) {
            VirtualPath::Native => fs::read_to_string(path),
            VirtualPath::Mounted(mount, mapped, true) => {
                String::from_utf8(read_manifest(&mapped, mount, self.platform)?)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
            }
            VirtualPath::Mounted(_, mapped, false) => fs::read_to_string(mapped),
            VirtualPath::VirtualDir | VirtualPath::Missing => Err(not_found(path)),
        }
    }

    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        match self.split_virtual(path) {
            VirtualPath::Native => fs::metadata(path).map(to_file_metadata),
            VirtualPath::Mounted(_, mapped, _) => fs::metadata(mapped).map(to_file_metadata),
            VirtualPath::VirtualDir => Ok(FileMetadata::new(false, true, false)),
            VirtualPath::Missing => Err(not_found(path)),
        }
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        match self.split_virtual(path) {
            VirtualPath::Native => fs::symlink_metadata(path).map(to_file_metadata),
            VirtualPath::Mounted(_, mapped, _) => {
                fs::symlink_metadata(mapped).map(to_file_metadata)
            }
            VirtualPath::VirtualDir => Ok(FileMetadata::new(false, true, false)),
            VirtualPath::Missing => Err(not_found(path)),
        }
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, ResolveError> {
        match self.split_virtual(path) {
            VirtualPath::Native => fs::read_link(path).map_err(ResolveError::from),
            VirtualPath::Mounted(_, mapped, _) => fs::read_link(mapped).map_err(ResolveError::from),
            VirtualPath::VirtualDir | VirtualPath::Missing => Err(not_found(path).into()),
        }
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        match self.split_virtual(path) {
            VirtualPath::Native => fs::canonicalize(path),
            VirtualPath::Mounted(_, mapped, _) => fs::canonicalize(mapped),
            VirtualPath::VirtualDir | VirtualPath::Missing => Err(not_found(path)),
        }
    }
}

/// What every import of a package needs from its `package.json`.
#[derive(Debug)]
struct Manifest {
    /// The name it exports itself under, if it has both a name and `exports`.
    self_reference: Option<String>,
    /// Whether `package.json` defines an `exports` field (even when unnamed).
    has_exports: bool,
    peers: Vec<String>,
}

impl Manifest {
    fn read(directory: &Path) -> Result<Manifest> {
        let manifest: Value = read_json(&directory.join("package.json"))?;
        let name = manifest["name"].as_str().filter(|name| !name.is_empty());
        let has_exports = !manifest["exports"].is_null();
        let peers = manifest["peerDependencies"].as_object();
        Ok(Manifest {
            self_reference: name.filter(|_| has_exports).map(str::to_string),
            has_exports,
            peers: peers.into_iter().flat_map(|peers| peers.keys().cloned()).collect(),
        })
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn resolve_options(
    platform: Platform,
    mode: Mode,
    allow_node_builtins: bool,
    kind: &str,
    modules: Vec<String>,
) -> ResolveOptions {
    let condition = match platform {
        Platform::Browser => "browser",
        Platform::Node => "node",
        Platform::Neutral => "default",
    };
    let alias_fields = match platform {
        Platform::Browser => vec![strings(&["browser"])],
        Platform::Node | Platform::Neutral => vec![],
    };
    ResolveOptions {
        alias_fields,
        builtin_modules: platform == Platform::Node || allow_node_builtins,
        condition_names: strings(&[kind, condition, mode.node_env(), "module", "default"]),
        extensions: strings(&EXTENSIONS),
        extension_alias: vec![
            (".js".into(), strings(&[".js", ".ts", ".tsx"])),
            (".jsx".into(), strings(&[".jsx", ".tsx"])),
            (".mjs".into(), strings(&[".mjs", ".mts"])),
            (".cjs".into(), strings(&[".cjs", ".cts"])),
        ],
        main_fields: strings(main_fields(platform)),
        // Other packages are only reachable through declared deps.
        modules,
        node_path: false,
        symlinks: false,
        ..ResolveOptions::default()
    }
}

impl ScopedResolvers {
    fn new(
        platform: Platform,
        mode: Mode,
        allow_node_builtins: bool,
        mounts: HashMap<String, Mount>,
    ) -> Self {
        let fs = ScopedFs::new(mounts, platform);
        let modules = vec![VIRTUAL_DEPS.into()];
        let import = ResolverGeneric::new_with_file_system(
            fs.clone(),
            resolve_options(platform, mode, allow_node_builtins, "import", modules.clone()),
        );
        let require = ResolverGeneric::new_with_file_system(
            fs.clone(),
            resolve_options(platform, mode, allow_node_builtins, "require", modules),
        );
        ScopedResolvers { import, require, fs }
    }
}

impl NpmResolver {
    /// Other methods take positions in `packages`, whose directories are relative to `root`.
    pub fn new(
        root: &Path,
        packages: &[NpmPackage],
        platform: Platform,
        mode: Mode,
        allow_node_builtins: bool,
    ) -> NpmResolver {
        let package_ids = packages
            .iter()
            .enumerate()
            .map(|(index, package)| (package.id.clone(), index))
            .collect();
        let states = packages
            .iter()
            .map(|package| PackageState {
                package: package.clone(),
                manifest: OnceLock::new(),
                deps: OnceLock::new(),
                self_exports: OnceLock::new(),
            })
            .collect();
        NpmResolver {
            import: Resolver::new(resolve_options(
                platform,
                mode,
                allow_node_builtins,
                "import",
                vec![],
            )),
            require: Resolver::new(resolve_options(
                platform,
                mode,
                allow_node_builtins,
                "require",
                vec![],
            )),
            root: root.to_path_buf(),
            platform,
            mode,
            allow_node_builtins,
            package_ids,
            packages: states,
        }
    }

    fn manifest(&self, package: usize) -> Result<&Manifest> {
        let state = &self.packages[package];
        if let Some(manifest) = state.manifest.get() {
            return Ok(manifest);
        }
        let read = Manifest::read(&self.root.join(&state.package.directory))?;
        Ok(state.manifest.get_or_init(|| read))
    }

    fn deps_resolvers(&self, package: usize) -> &ScopedResolvers {
        self.packages[package].deps.get_or_init(|| {
            let mounts = self.packages[package]
                .package
                .deps
                .iter()
                .filter_map(|(name, id)| {
                    let &index = self.package_ids.get(id)?;
                    let dep = &self.packages[index].package;
                    let root = normalize_path(&self.root.join(&dep.directory));
                    Some((name.clone(), Mount { index, root, exports: dep.exports.clone() }))
                })
                .collect();
            ScopedResolvers::new(self.platform, self.mode, self.allow_node_builtins, mounts)
        })
    }

    fn self_exports_resolvers(&self, package: usize) -> &ScopedResolvers {
        self.packages[package].self_exports.get_or_init(|| {
            let root = normalize_path(&self.root.join(&self.packages[package].package.directory));
            let mount = Mount { index: package, root, exports: BTreeMap::new() };
            let mounts = HashMap::from([(SELF_PACKAGE.into(), mount)]);
            ScopedResolvers::new(self.platform, self.mode, self.allow_node_builtins, mounts)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_with<Fs: FileSystem>(
        &self,
        resolver: &ResolverGeneric<Fs>,
        package: usize,
        directory: &Path,
        specifier: &str,
        display_specifier: &str,
        fs: Option<&ScopedFs>,
    ) -> Result<Option<NpmTarget>> {
        let resolution = match resolver.resolve(directory, specifier) {
            Ok(resolution) => resolution,
            Err(ResolveError::Ignored(_)) => return Ok(Some(NpmTarget::Ignored)),
            Err(ResolveError::Builtin { resolved, .. }) => {
                return Ok(Some(NpmTarget::Builtin(resolved)));
            }
            Err(ResolveError::NotFound(missing)) if missing != specifier => {
                return Err(ResolveError::NotFound(missing)).with_context(|| {
                    format!("resolving `{display_specifier}` in {}", directory.display())
                });
            }
            Err(ResolveError::NotFound(_)) => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("resolving `{display_specifier}` in {}", directory.display())
                });
            }
        };
        let (target, package_root, path) = match fs.and_then(|fs| fs.unmount(resolution.path())) {
            Some((target, root, path)) => (target, root.to_path_buf(), path),
            None => {
                let entry = &self.packages[package].package;
                let root = normalize_path(&self.root.join(&entry.directory));
                (package, root, resolution.path().to_path_buf())
            }
        };
        if !is_contained_in_package(&path, &package_root) {
            let id = &self.packages[target].package.id;
            bail!("`{display_specifier}` in {id} escapes package root {}", package_root.display());
        }
        let manifest = resolution.package_json().and_then(|manifest| {
            let (manifest_owner, manifest_path) = match fs.and_then(|fs| fs.unmount(&manifest.path))
            {
                Some((owner, _, mapped)) => (owner, mapped),
                None => (package, manifest.path.to_path_buf()),
            };
            let inside = manifest_owner == target
                && normalize_path(&manifest_path).starts_with(&package_root);
            inside.then_some((manifest, manifest_path))
        });
        let side_effects = manifest.as_ref().and_then(|(manifest, manifest_path)| {
            let relative = path.strip_prefix(manifest_path.parent()?).ok()?;
            PackageJson::from_oxc_pkg_json(manifest)
                .check_side_effects_for(&relative.to_string_lossy())
        });
        let package_json = manifest.map(|(_, manifest_path)| manifest_path);
        Ok(Some(NpmTarget::Module(NpmModule { path, package_json, side_effects })))
    }

    /// Resolves a relative, `#imports`, `browser`-mapped, or self-referencing specifier within `package`.
    pub fn resolve_from(
        &self,
        package: usize,
        directory: &Path,
        specifier: &str,
        is_require: bool,
    ) -> Result<Option<NpmTarget>> {
        if specifier.starts_with('#') || self.platform == Platform::Browser {
            let scoped = self.deps_resolvers(package);
            let resolver = if is_require { &scoped.require } else { &scoped.import };
            return self.resolve_with(
                resolver,
                package,
                directory,
                specifier,
                specifier,
                Some(&scoped.fs),
            );
        }
        let resolver = if is_require { &self.require } else { &self.import };
        self.resolve_with(resolver, package, directory, specifier, specifier, None)
    }

    /// Resolves a package's public `subpath`: declared exports first, then `package.json`'s
    /// `exports`, then its `browser`/`module`/`main`.
    pub fn resolve_package(
        &self,
        package: usize,
        subpath: &str,
        is_require: bool,
    ) -> Result<Option<NpmTarget>> {
        let NpmPackage { id, directory, exports, .. } = &self.packages[package].package;
        let package_dir = self.root.join(directory);
        if let Some(file) = exports.get(subpath) {
            ensure!(
                is_safe_package_subpath(file),
                "{id}: export `{subpath}` points outside package at `{file}`"
            );
            return self.resolve_from(package, &package_dir, &format!("./{file}"), is_require);
        }
        let manifest = self.manifest(package)?;
        if let Some(name) = &manifest.self_reference {
            let specifier = format!("{name}{}", &subpath[1..]);
            return self.resolve_from(package, &package_dir, &specifier, is_require);
        }
        if manifest.has_exports {
            let scoped = self.self_exports_resolvers(package);
            let resolver = if is_require { &scoped.require } else { &scoped.import };
            let specifier = format!("{SELF_PACKAGE}{}", &subpath[1..]);
            return self.resolve_with(
                resolver,
                package,
                &package_dir,
                &specifier,
                subpath,
                Some(&scoped.fs),
            );
        }
        self.resolve_from(package, &package_dir, subpath, is_require)
    }

    /// Names of the packages that `package` expects its user to provide.
    pub fn peers(&self, package: usize) -> Result<&[String]> {
        Ok(&self.manifest(package)?.peers)
    }
}
