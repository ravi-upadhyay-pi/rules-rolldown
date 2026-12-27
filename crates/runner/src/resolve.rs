//! Resolves imports between the libraries of one link, using only declared metadata.

use crate::manifest::{Library, is_declaration};
use anyhow::{Result, bail, ensure};
use std::collections::{HashMap, HashSet};

/// Where an import leads.
#[derive(Debug, Eq, PartialEq)]
pub enum Target {
    File {
        library: usize,
        path: String,
    },
    /// A subpath (`.` or `./client`) of an npm package; files are chosen by its `package.json`.
    Npm {
        library: usize,
        subpath: String,
    },
}

impl Target {
    pub fn library(&self) -> usize {
        match self {
            Target::File { library, .. } | Target::Npm { library, .. } => *library,
        }
    }
}

/// Libraries indexed by id and by owned file.
#[derive(Debug)]
pub struct Graph {
    pub libraries: Vec<Library>,
    by_id: HashMap<String, usize>,
    owners: HashMap<String, usize>,
    /// Libraries whose private files are importable, for white-box tests.
    associates: HashSet<String>,
}

const EXTENSIONS: [&str; 9] = ["", ".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".cjs", ".json"];

impl Graph {
    /// Fails when a library appears twice or two libraries own the same file.
    pub fn new(libraries: Vec<Library>, associates: &[String]) -> Result<Graph> {
        let mut by_id = HashMap::new();
        let mut owners: HashMap<String, usize> = HashMap::new();
        for (index, library) in libraries.iter().enumerate() {
            ensure!(
                by_id.insert(library.id.clone(), index).is_none(),
                "{} is linked twice; each library may appear in only one form",
                library.id
            );
            for path in library.srcs.keys() {
                if let Some(other) = owners.insert(path.clone(), index) {
                    let other = &libraries[other].id;
                    bail!("{path} belongs to both {other} and {}", library.id);
                }
            }
        }
        let associates = associates.iter().cloned().collect();
        Ok(Graph { libraries, by_id, owners, associates })
    }

    pub fn library(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    pub fn owner(&self, path: &str) -> Option<usize> {
        self.owners.get(path).copied()
    }

    /// Resolves an import made by a first-party file; `None` when nothing declared provides it.
    pub fn resolve(&self, importer: usize, path: &str, specifier: &str) -> Result<Option<Target>> {
        let library = &self.libraries[importer];
        if is_relative(specifier) {
            return self.resolve_relative(importer, path, specifier);
        }
        let (name, subpath) = split_specifier(specifier);
        if name == library.name {
            return self.resolve_export(importer, &subpath, specifier).map(Some);
        }
        self.resolve_dependency(library, specifier)
    }

    /// Resolves a bare import through the importer's own deps or npm self-reference.
    pub fn resolve_dependency(&self, library: &Library, specifier: &str) -> Result<Option<Target>> {
        let (name, subpath) = split_specifier(specifier);
        let target = library.deps.get(name).and_then(|id| self.library(id)).or_else(|| {
            (library.package.is_some() && library.name == name)
                .then(|| self.library(&library.id))
                .flatten()
        });
        let Some(target) = target else {
            return Ok(None);
        };
        if self.libraries[target].package.is_some() {
            return Ok(Some(Target::Npm { library: target, subpath }));
        }
        self.resolve_export(target, &subpath, specifier).map(Some)
    }

    /// The module behind a library's public `subpath`.
    pub fn resolve_export(&self, target: usize, subpath: &str, specifier: &str) -> Result<Target> {
        let library = &self.libraries[target];
        let path = match &library.exports {
            Some(exports) => exports.get(subpath).cloned(),
            None => single_module(library).filter(|_| subpath == "."),
        };
        match path {
            Some(path) => Ok(Target::File { library: target, path }),
            None => bail!("`{specifier}`: {} does not export `{subpath}`", library.id),
        }
    }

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

fn single_module(library: &Library) -> Option<String> {
    let mut modules = library.srcs.keys().filter(|path| !is_declaration(path));
    let module = modules.next()?;
    modules.next().is_none().then(|| module.clone())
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
