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
use std::path::{Path, PathBuf};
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
    package.parse().ok().map(Node::Package)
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
