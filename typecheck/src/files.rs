//! Presents libraries and npm packages to the compiler as one project, read in place.
//!
//! ```text
//! /src/<logical path>              library sources
//! /npm/<n>/node_modules/<name>/    one npm package; it sees no others
//! /assets.d.ts                     types of stylesheets and other assets
//! ```

use library_graph::manifest::{Loader, extension};
use library_graph::resolve::{Graph, Node};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tsrs_vfs::{Entries, FS, FileInfo, osvfs};

pub const SOURCES: &str = "/src";
pub const ASSETS: &str = "/assets.d.ts";

/// Virtual path for a first-party source file.
pub fn source_path(logical_path: &str) -> String {
    format!("{SOURCES}/{logical_path}")
}

/// Virtual root for one npm package. Each package gets its own `/npm/<n>` slot so multiple
/// versions of the same package coexist without seeing one another's files.
pub fn package_path(graph: &Graph, package: usize) -> String {
    format!("/npm/{package}/node_modules/{}", graph.packages[package].name)
}

/// The library or package that owns the file at `path`.
pub fn owner(graph: &Graph, path: &str) -> Option<Node> {
    if let Some(logical_path) = path.strip_prefix("/src/") {
        return graph.owner(logical_path).map(Node::Library);
    }
    let (package, _) = path.strip_prefix("/npm/")?.split_once('/')?;
    package.parse().ok().filter(|&package| package < graph.packages.len()).map(Node::Package)
}

/// The sole library or package owning `directory`, or `None` if shared or outside the graph.
pub fn directory_owner(graph: &Graph, directory: &str) -> Option<Node> {
    let directory = directory.trim_end_matches('/');
    if let Some(rest) = directory.strip_prefix("/npm/") {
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
            prefix.is_empty()
                || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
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
    /// Directories that exist only because something in the project is below them.
    directories: HashSet<PathBuf>,
    assets: String,
}

impl ProjectFiles {
    /// Paths in `graph` are relative to `root`.
    pub fn new(root: &Path, graph: Arc<Graph>) -> ProjectFiles {
        let sources = graph.libraries.iter().flat_map(|library| library.srcs.keys());
        let sources = sources.map(|path| source_path(path));
        let packages = (0..graph.packages.len()).map(|package| package_path(&graph, package));
        let paths = sources.chain(packages).map(PathBuf::from);
        // Precompute virtual ancestor directories (`/src`, `/npm/<n>/node_modules`, ...) that
        // exist in the synthesized tree even though they have no real directory on disk.
        let directories =
            paths.flat_map(|path| path.ancestors().skip(1).map(PathBuf::from).collect::<Vec<_>>());
        ProjectFiles {
            root: root.to_path_buf(),
            directories: directories.collect(),
            assets: asset_types(&graph),
            graph,
        }
    }

    /// Where `path` is on disk.
    fn locate(&self, path: &str) -> Option<String> {
        let file = match owner(&self.graph, path)? {
            Node::Library(library) => {
                let library = &self.graph.libraries[library];
                let logical_path = path.strip_prefix("/src/")?;
                // Hide CSS and binary assets from the VFS so TypeScript falls back to the
                // wildcard module declarations synthesized in `/assets.d.ts`.
                let is_module = matches!(library.loader(logical_path), Loader::Code | Loader::Json);
                self.root.join(library.srcs.get(logical_path).filter(|_| is_module)?)
            }
            Node::Package(package) => {
                let directory = &self.graph.packages.get(package)?.directory;
                let path = Path::new(path).strip_prefix(package_path(&self.graph, package)).ok()?;
                if path.components().any(|component| matches!(component, Component::ParentDir)) {
                    return None;
                }
                self.root.join(directory).join(path)
            }
        };
        Some(file.to_string_lossy().into_owned())
    }
}

/// Declares stylesheets and assets as the bundler presents them.
fn asset_types(graph: &Graph) -> String {
    let mut modules = BTreeMap::new();
    for library in &graph.libraries {
        for path in library.srcs.keys() {
            let exported = match library.loader(path) {
                Loader::Code | Loader::Json => continue,
                Loader::Css => "Record<string, string>",
                Loader::Text | Loader::DataUrl | Loader::Url => "string",
            };
            modules.insert(extension(path), exported);
        }
    }
    let declare = |(extension, exported)| {
        format!(
            "declare module \"*.{extension}\" {{ const value: {exported}; export default value; }}\n"
        )
    };
    modules.into_iter().map(declare).collect()
}

const READ_ONLY: &str = "type checking writes no files";

impl FS for ProjectFiles {
    fn use_case_sensitive_file_names(&self) -> bool {
        true
    }

    fn file_exists(&self, path: &str) -> bool {
        path == ASSETS || self.locate(path).is_some_and(|file| osvfs::fs().file_exists(&file))
    }

    fn read_file(&self, path: &str) -> Option<String> {
        if path == ASSETS {
            return Some(self.assets.clone());
        }
        osvfs::fs().read_file(&self.locate(path)?)
    }

    fn directory_exists(&self, path: &str) -> bool {
        self.directories.contains(Path::new(path))
            || self.locate(path).is_some_and(|file| osvfs::fs().directory_exists(&file))
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        self.locate(path).map(|file| osvfs::fs().get_accessible_entries(&file)).unwrap_or_default()
    }

    fn stat(&self, path: &str) -> Option<FileInfo> {
        osvfs::fs().stat(&self.locate(path)?)
    }

    /// Build systems link files from elsewhere, but each belongs where the project shows it.
    fn realpath(&self, path: &str) -> String {
        path.to_string()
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
        let files = ProjectFiles::new(dir.path(), sample_graph());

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
}
