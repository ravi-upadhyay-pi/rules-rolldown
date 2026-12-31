//! Resolves imports between libraries and npm packages, using only declared metadata.

use crate::manifest::{Library, NpmPackage, virtual_patterns_error};
use anyhow::{Result, bail, ensure};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Position in [`Graph::libraries`] or [`Graph::packages`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Node {
    Library(usize),
    Package(usize),
}

/// Where an import leads.
#[derive(Debug, Eq, PartialEq)]
pub enum Target {
    File {
        library: usize,
        path: String,
    },
    /// A subpath (`.` or `./client`) of an npm package; files are chosen by its `package.json`.
    Package {
        package: usize,
        subpath: String,
    },
}

/// Libraries and packages indexed by id, and libraries by owned file.
#[derive(Debug)]
pub struct Graph {
    pub libraries: Vec<Library>,
    pub packages: Vec<NpmPackage>,
    by_id: HashMap<String, Node>,
    owners: HashMap<String, usize>,
    /// Libraries whose private files are importable, for white-box tests.
    associates: HashSet<String>,
}

const EXTENSIONS: [&str; 10] =
    ["", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".json"];

impl Graph {
    /// Fails when an id appears twice or two libraries own the same file.
    pub fn new(
        libraries: Vec<Library>,
        packages: Vec<NpmPackage>,
        associates: &[String],
    ) -> Result<Graph> {
        let library_ids = libraries.iter().enumerate();
        let library_ids = library_ids.map(|(index, library)| (&library.id, Node::Library(index)));
        let package_ids = packages.iter().enumerate();
        let package_ids = package_ids.map(|(index, package)| (&package.id, Node::Package(index)));
        let mut by_id = HashMap::new();
        for (id, node) in library_ids.chain(package_ids) {
            ensure!(
                by_id.insert(id.clone(), node).is_none(),
                "{id} is linked twice; each library may appear in only one form"
            );
        }
        let mut owners: HashMap<String, usize> = HashMap::new();
        for (index, library) in libraries.iter().enumerate() {
            if let Some(error) = virtual_patterns_error("bundle_imports", &library.bundle_imports) {
                bail!("{}: {error}", library.id);
            }
            for path in library.srcs.keys() {
                if let Some(other) = owners.insert(path.clone(), index) {
                    let other = &libraries[other].id;
                    bail!("{path} belongs to both {other} and {}", library.id);
                }
            }
        }
        let associates = associates.iter().cloned().collect();
        Ok(Graph { libraries, packages, by_id, owners, associates })
    }

    pub fn node(&self, id: &str) -> Option<Node> {
        self.by_id.get(id).copied()
    }

    pub fn owner(&self, path: &str) -> Option<usize> {
        self.owners.get(path).copied()
    }

    /// Whether the private files of `library` are importable.
    pub fn is_associate(&self, library: usize) -> bool {
        self.associates.contains(&self.libraries[library].id)
    }

    /// Import name to id of what `node` depends on.
    pub fn deps(&self, node: Node) -> &BTreeMap<String, String> {
        match node {
            Node::Library(library) => &self.libraries[library].deps,
            Node::Package(package) => &self.packages[package].deps,
        }
    }

    /// Id of the library or package that `target` belongs to.
    pub fn target_id(&self, target: &Target) -> &str {
        match target {
            Target::File { library, .. } => &self.libraries[*library].id,
            Target::Package { package, .. } => &self.packages[*package].id,
        }
    }

    /// Resolves an import made by a library's file; `None` when nothing declared provides it.
    pub fn resolve(&self, importer: usize, path: &str, specifier: &str) -> Result<Option<Target>> {
        if is_relative(specifier) {
            return self.resolve_relative(importer, path, specifier);
        }
        self.resolve_name(Node::Library(importer), specifier)
    }

    /// Resolves an import by name, which is one of the importer's deps or the importer itself.
    pub fn resolve_name(&self, importer: Node, specifier: &str) -> Result<Option<Target>> {
        let own_name = match importer {
            Node::Library(library) => &self.libraries[library].name,
            Node::Package(package) => &self.packages[package].name,
        };
        let (name, subpath) = split_specifier(specifier);
        let itself = (name == own_name).then_some(importer);
        let target = self.deps(importer).get(name).and_then(|id| self.node(id)).or(itself);
        target.map(|target| self.resolve_export(target, subpath, specifier)).transpose()
    }

    /// What `target` provides as its public `subpath`.
    pub fn resolve_export(&self, target: Node, subpath: String, specifier: &str) -> Result<Target> {
        let target = match target {
            Node::Package(package) => return Ok(Target::Package { package, subpath }),
            Node::Library(library) => library,
        };
        let library = &self.libraries[target];
        match library.public_modules().get(subpath.as_str()) {
            Some(path) => Ok(Target::File { library: target, path: path.to_string() }),
            None => bail!("`{specifier}`: {} does not export `{subpath}`", library.id),
        }
    }

    /// Resolves a relative import from `path`, enforcing that cross-library targets are declared
    /// in `deps` and either publicly exported or listed in `associates`.
    fn resolve_relative(
        &self,
        importer: usize,
        path: &str,
        specifier: &str,
    ) -> Result<Option<Target>> {
        let base = join(path, specifier);
        let Some((path, &owner)) = candidates(&base).find_map(|path| {
            let owner = self.owners.get(&path)?;
            Some((path, owner))
        }) else {
            return Ok(None);
        };
        let target = &self.libraries[owner];
        if owner != importer {
            let library = &self.libraries[importer];
            ensure!(
                cell(&library.id) == cell(&target.id),
                "`{specifier}` belongs to {} in another cell; import it by name",
                target.id
            );
            ensure!(
                library.deps.values().any(|id| *id == target.id),
                "`{specifier}` belongs to {}; add it to `deps`",
                target.id
            );
            ensure!(
                target.is_public(&path) || self.is_associate(owner),
                "`{specifier}` is private to {}; import one of its `exports`",
                target.id
            );
        }
        Ok(Some(Target::File { library: owner, path }))
    }
}

/// Cell prefix of a target id such as `app//ui:ui`, or empty when unqualified.
pub fn cell(id: &str) -> &str {
    id.split_once("//").map_or("", |(cell, _)| cell.strip_prefix('@').unwrap_or(cell))
}

/// Logical path relative to the cell of `library_id`, for user-facing glob matching.
pub fn cell_relative_path<'a>(library_id: &str, path: &'a str) -> &'a str {
    let prefix = cell(library_id);
    if prefix.is_empty() {
        return path;
    }
    path.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('/')).unwrap_or(path)
}

/// Removes `.` and `..` lexically without reading the filesystem.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            component => normalized.push(component),
        }
    }
    normalized
}

/// Whether `path` is a non-empty relative path without `..`, root, or prefix components.
pub fn is_safe_package_subpath(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::CurDir | Component::Normal(_)))
}

/// Whether `resolved` stays within `package_root`, both lexically and after following symlinks.
pub fn is_contained_in_package(resolved: &Path, package_root: &Path) -> bool {
    if !normalize_path(resolved).starts_with(normalize_path(package_root)) {
        return false;
    }
    let (Ok(real_path), Ok(real_root)) =
        (fs::canonicalize(resolved), fs::canonicalize(package_root))
    else {
        return false;
    };
    real_path.starts_with(&real_root)
}

pub fn is_relative(specifier: &str) -> bool {
    specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../")
}

/// `@app/ui/badge` becomes `("@app/ui", "./badge")`.
pub fn split_specifier(specifier: &str) -> (&str, String) {
    let separators = if specifier.starts_with('@') { 1 } else { 0 };
    let end =
        specifier.match_indices('/').nth(separators).map_or(specifier.len(), |(index, _)| index);
    let subpath = specifier[end..].trim_matches('/');
    let subpath = if subpath.is_empty() { ".".into() } else { format!("./{subpath}") };
    (&specifier[..end], subpath)
}

/// Joins `specifier` onto the directory of `path`, lexically.
fn join(path: &str, specifier: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Exact file, TypeScript behind a JS import extension, added extension, then directory index.
fn candidates(base: &str) -> impl Iterator<Item = String> {
    let aliases: &[(&str, &[&str])] =
        &[(".js", &[".ts", ".tsx"]), (".jsx", &[".tsx"]), (".mjs", &[".mts"]), (".cjs", &[".cts"])];
    let typescript = aliases.iter().find_map(|(from, to)| {
        let stem = base.strip_suffix(from)?;
        Some(to.iter().map(move |extension| format!("{stem}{extension}")))
    });
    let added = EXTENSIONS.iter().map(move |extension| format!("{base}{extension}"));
    let prefix = if base.is_empty() { String::new() } else { format!("{base}/") };
    let index = EXTENSIONS[1..].iter().map(move |extension| format!("{prefix}index{extension}"));
    added.chain(typescript.into_iter().flatten()).chain(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(id: &str, srcs: &[&str], deps: &[(&str, &str)]) -> Library {
        Library {
            id: id.into(),
            srcs: srcs.iter().map(|path| ((*path).into(), (*path).into())).collect(),
            deps: deps.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn cell_extracts_qualified_and_unqualified_ids() {
        // Arrange: qualified, `@`-prefixed, and unqualified target ids.
        let ids = ["app//ui:ui", "@other//pkg:lib", "//app"];

        // Act: extract each cell name.
        let cells = ids.map(cell);

        // Assert: leading `@` is stripped and unqualified ids return empty.
        assert_eq!(cells, ["app", "other", ""]);
    }

    #[test]
    fn resolve_relative_across_cells_fails_even_when_declared_in_deps() {
        // Arrange: two libraries in different cells where `cell_a` depends on `cell_b`.
        let libs = vec![
            library("cell_a//ui:a", &["cell_a/ui/a.ts"], &[("b", "cell_b//ui:b")]),
            library("cell_b//ui:b", &["cell_b/ui/b.ts"], &[]),
        ];
        let graph = Graph::new(libs, vec![], &[]).unwrap();

        // Act: resolve a relative import crossing from `cell_a` into `cell_b`.
        let error = graph.resolve(0, "cell_a/ui/a.ts", "../../cell_b/ui/b").unwrap_err();

        // Assert: cross-cell relative imports are rejected.
        assert!(error.to_string().contains("in another cell"), "{error}");
    }

    #[test]
    fn resolve_relative_unprefixed_same_package_across_cells_fails() {
        // Arrange: two libraries in different cells with unprefixed paths in the same package.
        let libs = vec![
            library("cell_a//ui:a", &["ui/a.ts"], &[("b", "cell_b//ui:b")]),
            library("cell_b//ui:b", &["ui/b.ts"], &[]),
        ];
        let graph = Graph::new(libs, vec![], &[]).unwrap();

        // Act: resolve a sibling relative import across cells.
        let error = graph.resolve(0, "ui/a.ts", "./b").unwrap_err();

        // Assert: relative lookup cannot leak into the other cell.
        assert!(error.to_string().contains("in another cell"), "{error}");
    }

    #[test]
    fn cell_relative_path_strips_only_exact_cell_prefix() {
        // Arrange: qualified, `@`-prefixed, unqualified, and partial-prefix ids.
        let cases = [
            ("cell_a//ui:a", "cell_a/ui/button.tsx", "ui/button.tsx"),
            ("@cell_a//ui:a", "cell_a/ui/button.tsx", "ui/button.tsx"),
            ("cell_a//ui:a", "cell_ab/ui/button.tsx", "cell_ab/ui/button.tsx"),
            ("//ui:a", "ui/button.tsx", "ui/button.tsx"),
        ];

        // Act: strip the cell prefix from each path.
        let actual: Vec<_> =
            cases.iter().map(|(id, path, _)| cell_relative_path(id, path)).collect();

        // Assert: only the exact `<cell>/` prefix is removed.
        let expected: Vec<_> = cases.iter().map(|(_, _, expected)| *expected).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn graph_new_rejects_unrestricted_and_path_bundle_imports() {
        // Arrange: invalid `bundle_imports` declarations covering wildcards and filesystem paths.
        let cases = ["", "*", "a*b", "/*", "/abs/file", "./rel", "../rel", ".*", "..*", "a/../b"];

        // Act: construct a graph for each declaration.
        let errors: Vec<_> = cases
            .iter()
            .map(|pattern| {
                let mut lib = library("app//a:a", &["app/a/a.ts"], &[]);
                lib.bundle_imports = vec![(*pattern).into()];
                Graph::new(vec![lib], vec![], &[]).unwrap_err().to_string()
            })
            .collect();

        // Assert: every unsafe pattern is rejected with `bundle_imports` named.
        for error in errors {
            assert!(error.contains("`bundle_imports`"), "{error}");
        }
    }

    #[test]
    fn is_safe_package_subpath_rejects_traversal_and_absolute() {
        // Arrange: valid and unsafe package export subpaths.
        let valid = ["index.js", "./src/index.ts", "dist/esm/mod.mjs"];
        let unsafe_paths = ["", "../other/index.js", "src/../../secret.js", "/etc/passwd"];

        // Act: validate each subpath.
        let valid_ok = valid.iter().all(|path| is_safe_package_subpath(path));
        let unsafe_rejected = unsafe_paths.iter().all(|path| !is_safe_package_subpath(path));

        // Assert: only relative paths contained in the package pass.
        assert!(valid_ok);
        assert!(unsafe_rejected);
    }

    #[test]
    fn is_contained_in_package_rejects_symlink_even_near_symlinked_manifest() {
        // Arrange: a package whose `package.json` and `index.js` both symlink into `outside/`.
        let root = std::env::temp_dir().join(format!("rr-contain-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let package = root.join("pkg");
        let outside = root.join("outside");
        fs::create_dir_all(&package).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("package.json"), "{}").unwrap();
        fs::write(outside.join("index.js"), "").unwrap();
        std::os::unix::fs::symlink(outside.join("package.json"), package.join("package.json"))
            .unwrap();
        std::os::unix::fs::symlink(outside.join("index.js"), package.join("index.js")).unwrap();

        // Act: check containment for the symlinked source file.
        let allowed = is_contained_in_package(&package.join("index.js"), &package);
        let _ = fs::remove_dir_all(&root);

        // Assert: symlinked targets outside the package root are always rejected.
        assert!(!allowed);
    }

    #[test]
    fn resolve_extension_aliases_match_typescript_files() {
        // Arrange: a library containing `.mts`, `.cts`, and `.tsx` sources imported by JS extensions.
        let libs =
            vec![library("app//ui:a", &["ui/main.ts", "ui/a.mts", "ui/b.cts", "ui/c.tsx"], &[])];
        let graph = Graph::new(libs, vec![], &[]).unwrap();
        let specifiers = ["./a.mjs", "./b.cjs", "./c.jsx"];

        // Act: resolve each JS-extension import.
        let resolved: Vec<_> = specifiers
            .iter()
            .map(|specifier| match graph.resolve(0, "ui/main.ts", specifier).unwrap().unwrap() {
                Target::File { path, .. } => path,
                target => panic!("expected file target, got {target:?}"),
            })
            .collect();

        // Assert: each extension resolves to its matching TypeScript file.
        assert_eq!(resolved, ["ui/a.mts", "ui/b.cts", "ui/c.tsx"]);
    }

    #[test]
    fn resolve_extensionless_cts_and_index_cts() {
        // Arrange: a library containing `.cts` modules imported without extensions.
        let libs =
            vec![library("app//ui:a", &["ui/main.ts", "ui/mod.cts", "ui/dir/index.cts"], &[])];
        let graph = Graph::new(libs, vec![], &[]).unwrap();
        let specifiers = ["./mod", "./dir"];

        // Act: resolve each extensionless import.
        let resolved: Vec<_> = specifiers
            .iter()
            .map(|specifier| match graph.resolve(0, "ui/main.ts", specifier).unwrap().unwrap() {
                Target::File { path, .. } => path,
                target => panic!("expected file target, got {target:?}"),
            })
            .collect();

        // Assert: `.cts` files match both direct and directory index lookups.
        assert_eq!(resolved, ["ui/mod.cts", "ui/dir/index.cts"]);
    }
}
