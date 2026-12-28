//! Resolves imports for the compiler: names through the [`Graph`], files by TypeScript's own rules.

use crate::files::{ASSETS, owner, package_path, source_path};
use library_graph::manifest::NpmPackage;
use library_graph::resolve::{Graph, Node, Target};
use std::collections::BTreeMap;
use std::sync::Arc;
use tsrs_core::tspath::is_external_module_name_relative;
use tsrs_core::{P, ResolutionMode};
use tsrs_module::{
    DefaultResolver, DiagAndArgs, ResolutionData, ResolvedModule, ResolvedProjectReference,
    ResolvedTypeReferenceDirective, Resolver, get_types_package_name, parse_package_name,
};

type Resolved = Result<(P<ResolvedModule>, Vec<DiagAndArgs>), String>;

/// `tsrs_module::Resolver` backed by [`Graph`]. Bare imports follow each node's declared
/// dependencies instead of walking `node_modules` up the filesystem.
pub struct GraphResolver {
    pub graph: Arc<Graph>,
    /// Import name to id of packages that only provide types.
    pub types: Arc<BTreeMap<String, String>>,
    /// Finds files, and sees each npm package on its own.
    pub files: DefaultResolver<'static>,
}

impl GraphResolver {
    /// Resolves a bare specifier through [`Graph`], falling back to a matching `@types/*` package
    /// when the implementation is untyped JavaScript or missing.
    fn resolve_name(&self, importer: Node, name: &str, mode: ResolutionMode) -> Resolved {
        // An import that breaks the graph's rules is left unresolved, which is a type error.
        let implementation = match self.graph.resolve_name(importer, name) {
            Ok(Some(Target::File { path, .. })) => {
                // Use a root virtual file as the caller so `DefaultResolver` resolves the exact
                // `/src/...` path without triggering package lookup.
                return self.files.resolve_module_name(&source_path(&path), ASSETS, mode, None);
            }
            Ok(Some(Target::Package { package, subpath })) => {
                self.resolve_package(package, &subpath, mode)?
            }
            Ok(None) | Err(_) => (P::new(ResolvedModule::default()), Vec::new()),
        };
        if is_typed(&implementation.0) {
            return Ok(implementation);
        }
        let Some(package) = self.types_package(Some(importer), name) else {
            return Ok(implementation);
        };
        let (_, subpath) = parse_package_name(name);
        let subpath = if subpath.is_empty() { ".".into() } else { format!("./{subpath}") };
        let types = self.resolve_package(package, &subpath, mode)?;
        Ok(if is_typed(&types.0) { types } else { implementation })
    }

    /// Resolves a package's public `subpath`: declared exports first, then its `package.json`.
    fn resolve_package(&self, package: usize, subpath: &str, mode: ResolutionMode) -> Resolved {
        let path = package_path(&self.graph, package);
        let NpmPackage { name, exports, .. } = &self.graph.packages[package];
        let specifier = match exports.get(subpath) {
            Some(file) => format!("{path}/{file}"),
            None => format!("{name}{}", &subpath[1..]),
        };
        // Anchor inside `/npm/<n>/node_modules/<name>/package.json` so tsrs applies that
        // package's own `exports` and `types` fields in isolation.
        self.files.resolve_module_name(&specifier, &format!("{path}/package.json"), mode, None)
    }

    /// The package that declares types for `name`: a direct dep first, then one listed in `types`,
    /// then any, because dependencies use types in their public signatures.
    fn types_package(&self, importer: Option<Node>, name: &str) -> Option<usize> {
        let (name, _) = parse_package_name(name);
        let types_name = get_types_package_name(name);
        let deps = importer.map(|importer| self.graph.deps(importer));
        let find = |name: &str| {
            let id = deps.and_then(|deps| deps.get(name)).or_else(|| self.types.get(name))?;
            match self.graph.node(id)? {
                Node::Package(package) => Some(package),
                Node::Library(_) => None,
            }
        };
        let any = || self.graph.packages.iter().position(|package| package.name == types_name);
        find(&types_name).or_else(any).or_else(|| find(name))
    }
}

/// Whether a resolved module carries TypeScript types rather than plain JavaScript.
fn is_typed(module: &ResolvedModule) -> bool {
    [".ts", ".tsx", ".mts", ".cts", ".d.ts", ".d.mts", ".d.cts", ".json"]
        .contains(&module.extension())
}

impl Resolver for GraphResolver {
    fn resolve_module_name(
        &self,
        name: &str,
        containing_file: &str,
        mode: ResolutionMode,
        project: Option<&dyn ResolvedProjectReference>,
    ) -> Resolved {
        let within = || self.files.resolve_module_name(name, containing_file, mode, project);
        match owner(&self.graph, containing_file) {
            Some(importer) if !is_external_module_name_relative(name) => {
                // A package's own files come first: `#imports` and its name.
                if let Node::Package(_) = importer
                    && let Ok(found) = within()
                    && found.0.is_resolved()
                {
                    return Ok(found);
                }
                self.resolve_name(importer, name, mode)
            }
            // Relative imports and files outside the project graph follow standard path rules.
            _ => within(),
        }
    }

    fn resolve_module_name_from_directory(
        &self,
        name: &str,
        containing_directory: &str,
        mode: ResolutionMode,
    ) -> Resolved {
        // Synthesize a dummy file path so `owner()` attributes this directory to its library or
        // package before delegating to `resolve_module_name`.
        self.resolve_module_name(name, &format!("{containing_directory}/_.ts"), mode, None)
    }

    fn resolve_type_reference_directive(
        &self,
        name: &str,
        containing_file: &str,
        mode: ResolutionMode,
        project: Option<&dyn ResolvedProjectReference>,
    ) -> (P<ResolvedTypeReferenceDirective>, Vec<DiagAndArgs>) {
        // Anchor at the selected `@types/*` package so tsrs does not scan upward for `node_modules`.
        let package = self.types_package(owner(&self.graph, containing_file), name);
        let from = package.map(|package| package_path(&self.graph, package) + "/package.json");
        let from = from.as_deref().unwrap_or(containing_file);
        self.files.resolve_type_reference_directive(name, from, mode, project)
    }

    fn get_resolution_data(&self) -> P<ResolutionData> {
        self.files.get_resolution_data()
    }
}
