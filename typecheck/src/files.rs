//! Presents libraries and npm packages to the compiler as one project, read in place.
//!
//! ```text
//! /src/<logical path>              library sources
//! /npm/<n>/node_modules/<name>/    one npm package; it sees no others
//! ```
//!
//! A stylesheet or other asset `logo.svg` appears as `logo.d.svg.ts`, the declaration file that
//! TypeScript looks for when `logo.svg` is imported.

use library_graph::manifest::Loader;
use library_graph::resolve::{Graph, Node, is_contained_in_package, normalize_path};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::iter;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tsrs_vfs::{Entries, FS, FileInfo, osvfs};

pub const SOURCES: &str = "/src";

/// Virtual path for a first-party source file.
pub fn source_path(logical_path: &str) -> String {
    format!("{SOURCES}/{logical_path}")
}

/// Virtual root for one npm package. Each package gets its own `/npm/<n>` slot so multiple
/// versions of the same package coexist without seeing one another's files.
pub fn package_path(graph: &Graph, package: usize) -> String {
    format!("/npm/{package}/node_modules/{}", graph.packages[package].name)
}

/// Resolves `/npm/<slot>/node_modules/<name>[/<tail>]` to `(owning_package, tail)`.
/// For `<slot>`'s own name this returns `<slot>`; for a declared dependency name in `<slot>.deps`
/// it returns that dependency's slot so `tsrs_module` can resolve `#imports` targets natively.
fn npm_target<'a>(graph: &Graph, path: &'a str) -> Option<(usize, &'a str)> {
    let rest = path.strip_prefix("/npm/")?;
    let (slot, rest) = rest.split_once('/')?;
    let slot: usize = slot.parse().ok().filter(|&slot| slot < graph.packages.len())?;
    let rest = rest.strip_prefix("node_modules/")?;
    let (name, tail) = if rest.starts_with('@') {
        let first = rest.find('/')?;
        let second = rest[first + 1..].find('/').map(|offset| first + 1 + offset);
        match second {
            Some(end) => (&rest[..end], &rest[end + 1..]),
            None => (rest, ""),
        }
    } else {
        rest.split_once('/').unwrap_or((rest, ""))
    };
    let package = &graph.packages[slot];
    if name == package.name {
        return Some((slot, tail));
    }
    let dep = package.deps.get(name)?;
    match graph.node(dep)? {
        Node::Package(dep) => Some((dep, tail)),
        Node::Library(_) => None,
    }
}

fn has_safe_tail(tail: &str) -> bool {
    !Path::new(tail).components().any(|component| {
        matches!(component, Component::ParentDir | Component::RootDir | Component::Prefix(_))
    })
}

/// The library or package that owns the file at `path`.
pub fn owner(graph: &Graph, path: &str) -> Option<Node> {
    if let Some(logical_path) = path.strip_prefix("/src/") {
        let owner = graph.owner(logical_path);
        let owner = owner.or_else(|| graph.owner(&declared_asset(logical_path)?));
        return owner.map(Node::Library);
    }
    npm_target(graph, path).map(|(package, _)| Node::Package(package))
}

/// The asset that `path` declares the type of: `logo.svg` for `logo.d.svg.ts`.
pub fn declared_asset(path: &str) -> Option<String> {
    let (stem, extension) = path.strip_suffix(".ts")?.rsplit_once(".d.")?;
    (!extension.contains(['.', '/'])).then(|| format!("{stem}.{extension}"))
}

/// The sole library or package owning `directory`, or `None` if shared or outside the graph.
pub fn directory_owner(graph: &Graph, directory: &str) -> Option<Node> {
    let directory = directory.trim_end_matches('/');
    if let Some(rest) = directory.strip_prefix("/npm/") {
        if rest.contains("/node_modules/") {
            return npm_target(graph, directory).map(|(package, _)| Node::Package(package));
        }
        let package = rest.split('/').next()?;
        return package
            .parse()
            .ok()
            .filter(|&package| package < graph.packages.len())
            .map(Node::Package);
    }
    let prefix = if directory == "/src" { "" } else { directory.strip_prefix("/src/")? };
    let mut found = None;
    for (index, library) in graph.libraries.iter().enumerate() {
        let owns = library.srcs.keys().any(|path| {
            prefix.is_empty() || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
        });
        if owns && found.replace(index).is_some() {
            return None;
        }
    }
    found.map(Node::Library)
}

/// Read-only `tsrs_vfs::FS` that maps virtual `/src` and `/npm/<n>` paths directly to real files
/// on disk without copying or symlinking them.
pub struct ProjectFiles {
    root: PathBuf,
    graph: Arc<Graph>,
    /// Virtual root of each package in `graph`.
    packages: Vec<String>,
    /// Libraries reachable from the checked library through `deps`.
    reachable_libraries: Vec<bool>,
    /// Packages reachable from the checked library through `deps` and `types`.
    reachable_packages: Vec<bool>,
    /// Directories that exist only because something in the project is below them.
    directories: HashSet<PathBuf>,
}

enum File {
    Disk(String),
    /// Types of an asset.
    Declaration(&'static str),
}

impl ProjectFiles {
    /// Paths in `graph` are relative to `root`. Only nodes reachable from `checked` are visible.
    pub fn new(root: &Path, graph: Arc<Graph>, checked: usize) -> ProjectFiles {
        let (reachable_libraries, reachable_packages) = reachable(&graph, checked);
        let sources = graph
            .libraries
            .iter()
            .enumerate()
            .filter(|(index, _)| reachable_libraries[*index])
            .flat_map(|(_, library)| library.srcs.keys())
            .map(|path| source_path(path));
        let packages: Vec<_> =
            (0..graph.packages.len()).map(|package| package_path(&graph, package)).collect();
        let visible_packages = packages
            .iter()
            .enumerate()
            .filter(|(index, _)| reachable_packages[*index])
            .flat_map(|(index, path)| {
                let graph_ref = graph.as_ref();
                let deps = graph_ref.packages[index].deps.iter().filter_map(move |(name, id)| {
                    matches!(graph_ref.node(id), Some(Node::Package(_)))
                        .then(|| format!("/npm/{index}/node_modules/{name}"))
                });
                iter::once(path.clone()).chain(deps)
            });
        let paths = sources.chain(visible_packages).map(PathBuf::from);
        // Precompute virtual ancestor directories (`/src`, `/npm/<n>/node_modules`, ...) that
        // exist in the synthesized tree even though they have no real directory on disk.
        let directories =
            paths.flat_map(|path| path.ancestors().skip(1).map(PathBuf::from).collect::<Vec<_>>());
        ProjectFiles {
            root: root.to_path_buf(),
            directories: directories.collect(),
            packages,
            reachable_libraries,
            reachable_packages,
            graph,
        }
    }

    fn is_contained_in_package(&self, package: usize, candidate: &Path) -> bool {
        let package_root = self.root.join(&self.graph.packages[package].directory);
        is_contained_in_package(candidate, &package_root)
    }

    /// What `path` shows. A file on disk may not exist if it is in a package.
    fn locate(&self, path: &str) -> Option<File> {
        match owner(&self.graph, path)? {
            Node::Library(library) => {
                if !self.reachable_libraries[library] {
                    return None;
                }
                let library = &self.graph.libraries[library];
                let logical_path = path.strip_prefix("/src/")?;
                if let Some(file) = library.srcs.get(logical_path) {
                    // Assets are hidden so that TypeScript looks for their declarations.
                    return asset_types(logical_path, library.loader(logical_path))
                        .is_none()
                        .then(|| disk_file(self.root.join(file)));
                }
                let asset = declared_asset(logical_path)?;
                asset_types(&asset, library.loader(&asset)).map(File::Declaration)
            }
            Node::Package(_) => {
                let (package, tail) = npm_target(&self.graph, path)?;
                if !self.reachable_packages[package] || !has_safe_tail(tail) {
                    return None;
                }
                let package_root =
                    normalize_path(&self.root.join(&self.graph.packages[package].directory));
                let file = normalize_path(&package_root.join(tail));
                if !file.starts_with(&package_root) {
                    return None;
                }
                if fs::symlink_metadata(&file).is_ok()
                    && !self.is_contained_in_package(package, &file)
                {
                    return None;
                }
                let asset = declared_asset(&file.to_string_lossy()).filter(|asset| {
                    let asset = Path::new(asset);
                    !file.exists()
                        && fs::symlink_metadata(asset).is_ok()
                        && self.is_contained_in_package(package, asset)
                });
                let types = asset.and_then(|asset| asset_types(&asset, Loader::for_path(&asset)));
                Some(types.map_or_else(|| disk_file(file), File::Declaration))
            }
        }
    }

    fn on_disk(&self, path: &str) -> Option<String> {
        match self.locate(path)? {
            File::Disk(file) => Some(file),
            File::Declaration(_) => None,
        }
    }
}

fn reachable(graph: &Graph, checked: usize) -> (Vec<bool>, Vec<bool>) {
    let mut libraries = vec![false; graph.libraries.len()];
    let mut packages = vec![false; graph.packages.len()];
    let mut queue = VecDeque::from([Node::Library(checked)]);
    libraries[checked] = true;
    while let Some(node) = queue.pop_front() {
        let mut visit = |id: &str| {
            let Some(next) = graph.node(id) else {
                return;
            };
            let unseen = match next {
                Node::Library(index) if !libraries[index] => {
                    libraries[index] = true;
                    true
                }
                Node::Package(index) if !packages[index] => {
                    packages[index] = true;
                    true
                }
                _ => false,
            };
            if unseen {
                queue.push_back(next);
            }
        };
        match node {
            Node::Library(index) => {
                let library = &graph.libraries[index];
                for id in library.deps.values().chain(library.types.values()) {
                    visit(id);
                }
            }
            Node::Package(index) => {
                for id in graph.packages[index].deps.values() {
                    visit(id);
                }
            }
        }
    }
    (libraries, packages)
}

fn disk_file(path: PathBuf) -> File {
    File::Disk(path.to_string_lossy().into_owned())
}

/// Virtual declaration path for a file whose loader turns it into an asset module.
pub(crate) fn asset_declaration(path: &str, loader: Loader) -> Option<String> {
    asset_types(path, loader)?;
    let (stem, extension) = path.rsplit_once('.')?;
    (!extension.contains('/')).then(|| format!("{stem}.d.{extension}.ts"))
}

/// Declares what the bundler makes an asset export; `None` for code and JSON.
fn asset_types(path: &str, loader: Loader) -> Option<&'static str> {
    match loader {
        Loader::Code | Loader::Json => None,
        Loader::Css if path.ends_with(".module.css") => {
            Some("declare const classes: Record<string, string>;\nexport default classes;\n")
        }
        // Without `__esModule`, a declaration file may be imported as if it had a default export.
        Loader::Css => Some("export declare const __esModule: true;\n"),
        Loader::Text | Loader::DataUrl | Loader::Url => {
            Some("declare const asset: string;\nexport default asset;\n")
        }
    }
}

const READ_ONLY: &str = "type checking writes no files";

impl FS for ProjectFiles {
    fn use_case_sensitive_file_names(&self) -> bool {
        true
    }

    fn file_exists(&self, path: &str) -> bool {
        self.locate(path).is_some_and(|file| match file {
            File::Declaration(_) => true,
            // The build provides every declared source.
            File::Disk(file) => path.starts_with("/src/") || osvfs::fs().file_exists(&file),
        })
    }

    fn read_file(&self, path: &str) -> Option<String> {
        match self.locate(path)? {
            File::Declaration(types) => Some(types.into()),
            File::Disk(file) => osvfs::fs().read_file(&file),
        }
    }

    fn directory_exists(&self, path: &str) -> bool {
        self.directories.contains(Path::new(path))
            || self.on_disk(path).is_some_and(|file| osvfs::fs().directory_exists(&file))
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        self.on_disk(path).map(|file| osvfs::fs().get_accessible_entries(&file)).unwrap_or_default()
    }

    fn stat(&self, path: &str) -> Option<FileInfo> {
        osvfs::fs().stat(&self.on_disk(path)?)
    }

    /// Build systems link files from elsewhere, and mounted `#imports` dependency views resolve
    /// back to each dependency's own `/npm/<slot>` root so it sees its own dependency scope.
    fn realpath(&self, path: &str) -> String {
        match npm_target(&self.graph, path) {
            Some((package, tail)) if self.reachable_packages[package] && has_safe_tail(tail) => {
                if tail.is_empty() {
                    self.packages[package].clone()
                } else {
                    format!("{}/{tail}", self.packages[package])
                }
            }
            _ => path.to_string(),
        }
    }

    fn write_file(&self, _path: &str, _data: &str) -> Result<(), String> {
        Err(READ_ONLY.into())
    }

    fn append_file(&self, _path: &str, _data: &str) -> Result<(), String> {
        Err(READ_ONLY.into())
    }

    fn remove(&self, _path: &str) -> Result<(), String> {
        Err(READ_ONLY.into())
    }

    fn chtimes(&self, _: &str, _: SystemTime, _: SystemTime) -> Result<(), String> {
        Err(READ_ONLY.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use library_graph::manifest::{Library, NpmPackage, write_file};
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    fn sample_graph() -> Arc<Graph> {
        let app = Library {
            id: "//app".into(),
            srcs: BTreeMap::from([("app/main.ts".into(), "app/main.ts".into())]),
            ..Default::default()
        };
        let package = NpmPackage {
            id: "pkg@1.0.0".into(),
            name: "pkg".into(),
            directory: "npm/pkg".into(),
            deps: BTreeMap::new(),
            exports: BTreeMap::new(),
        };
        Arc::new(Graph::new(vec![app], vec![package], &[]).unwrap())
    }

    #[test]
    fn owner_out_of_bounds_package_returns_none() {
        // Arrange: a graph with a single package at index 0.
        let graph = sample_graph();

        // Act: look up an out-of-bounds package slot.
        let found = owner(&graph, "/npm/99/node_modules/pkg/index.d.ts");

        // Assert: invalid package indices are ignored.
        assert_eq!(found, None);
    }

    #[test]
    fn locate_parent_dir_in_package_path_returns_false() {
        // Arrange: a file outside the package directory on disk.
        let dir = tempdir().unwrap();
        write_file(&dir.path().join("npm/pkg/package.json"), "{}").unwrap();
        write_file(&dir.path().join("secret.d.ts"), "export const x: number;").unwrap();
        let files = ProjectFiles::new(dir.path(), sample_graph(), 0);

        // Act: check an unnormalized path with `..` segments inside the package root.
        let exists = files.file_exists("/npm/0/node_modules/pkg/../../secret.d.ts");

        // Assert: `Component::ParentDir` is rejected.
        assert!(!exists);
    }

    #[test]
    fn directory_owner_identifies_unique_src_directory_and_rejects_ambiguous() {
        // Arrange: one library under `app/` and two libraries sharing `shared/`.
        let libs = vec![
            Library {
                id: "//app".into(),
                srcs: BTreeMap::from([("app/main.ts".into(), "app/main.ts".into())]),
                ..Default::default()
            },
            Library {
                id: "//shared_a".into(),
                srcs: BTreeMap::from([("shared/a.ts".into(), "shared/a.ts".into())]),
                ..Default::default()
            },
            Library {
                id: "//shared_b".into(),
                srcs: BTreeMap::from([("shared/b.ts".into(), "shared/b.ts".into())]),
                ..Default::default()
            },
        ];
        let graph = Graph::new(libs, vec![], &[]).unwrap();

        // Act: look up unique, shared, and mismatched-prefix directories.
        let unique = directory_owner(&graph, "/src/app");
        let shared = directory_owner(&graph, "/src/shared");
        let wrong_prefix = directory_owner(&graph, "/src2/app");

        // Assert: only the uniquely owned `/src/app` directory maps to a library.
        assert_eq!(unique, Some(Node::Library(0)));
        assert_eq!(shared, None);
        assert_eq!(wrong_prefix, None);
    }

    #[test]
    fn owner_and_directory_owner_isolate_cross_cell_same_package_paths() {
        // Arrange: two libraries in different cells sharing the same package and filename.
        let libs = vec![
            Library {
                id: "cell_a//ui:ui".into(),
                srcs: BTreeMap::from([("cell_a/ui/button.ts".into(), "a/button.ts".into())]),
                ..Default::default()
            },
            Library {
                id: "cell_b//ui:ui".into(),
                srcs: BTreeMap::from([("cell_b/ui/button.ts".into(), "b/button.ts".into())]),
                ..Default::default()
            },
        ];
        let graph = Graph::new(libs, vec![], &[]).unwrap();

        // Act: look up file and directory owners for each cell.
        let file_a = owner(&graph, "/src/cell_a/ui/button.ts");
        let file_b = owner(&graph, "/src/cell_b/ui/button.ts");
        let dir_a = directory_owner(&graph, "/src/cell_a/ui");
        let dir_b = directory_owner(&graph, "/src/cell_b/ui");
        let bare_dir = directory_owner(&graph, "/src/ui");

        // Assert: each cell's files and directories stay distinct with no collision.
        assert_eq!(file_a, Some(Node::Library(0)));
        assert_eq!(file_b, Some(Node::Library(1)));
        assert_eq!(dir_a, Some(Node::Library(0)));
        assert_eq!(dir_b, Some(Node::Library(1)));
        assert_eq!(bare_dir, None);
    }
}
