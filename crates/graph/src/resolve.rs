//! Resolves imports between libraries and npm packages, using only declared metadata.

use crate::manifest::{Library, NpmPackage};
use anyhow::{Result, bail, ensure};
use std::collections::{BTreeMap, HashMap, HashSet};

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

const EXTENSIONS: [&str; 9] = ["", ".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".cjs", ".json"];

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
                library.deps.values().any(|id| *id == target.id),
                "`{specifier}` belongs to {}; add it to `deps`",
                target.id
            );
            ensure!(
                target.is_public(&path) || self.associates.contains(&target.id),
                "`{specifier}` is private to {}; import one of its `exports`",
                target.id
            );
        }
        Ok(Some(Target::File { library: owner, path }))
    }
}

pub fn is_relative(specifier: &str) -> bool {
    specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../")
}

/// `@app/ui/badge` becomes `("@app/ui", "./badge")`.
fn split_specifier(specifier: &str) -> (&str, String) {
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

/// Exact file, TypeScript behind a `.js` import, added extension, then directory index.
fn candidates(base: &str) -> impl Iterator<Item = String> {
    let typescript = base
        .strip_suffix(".js")
        .into_iter()
        .flat_map(|stem| [format!("{stem}.ts"), format!("{stem}.tsx")]);
    let added = EXTENSIONS.iter().map(move |extension| format!("{base}{extension}"));
    let prefix = if base.is_empty() { String::new() } else { format!("{base}/") };
    let index = EXTENSIONS[1..].iter().map(move |extension| format!("{prefix}index{extension}"));
    added.chain(typescript).chain(index)
}
