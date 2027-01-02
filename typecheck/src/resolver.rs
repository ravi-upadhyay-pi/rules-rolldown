//! Resolves imports for the compiler: names through the [`Graph`], files by TypeScript's own rules.

use crate::files::{
    asset_declaration, declared_asset, directory_owner, owner, package_path, source_path,
};
use library_graph::manifest::{Library, NpmPackage, is_declaration};
use library_graph::resolve::{Graph, Node, Target, cell, is_relative, is_safe_package_subpath};
use std::collections::{HashSet, VecDeque};
use std::iter;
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
    /// Index of the library being checked, used for top-level `compilerOptions.types`.
    pub checked: usize,
    /// Finds files, and sees each npm package on its own.
    pub files: DefaultResolver<'static>,
}

impl GraphResolver {
    /// Resolves a bare specifier through [`Graph`], falling back to a matching `@types/*` package
    /// when the implementation is untyped JavaScript or missing.
    fn resolve_name(&self, importer: Node, name: &str, mode: ResolutionMode) -> Resolved {
        let mut tried_package = None;
        let implementation = match self.graph.resolve_name(importer, name) {
            Ok(Some(Target::File { library, path })) => {
                let path = asset_declaration(&path, self.graph.libraries[library].loader(&path))
                    .unwrap_or(path);
                // Use a root virtual file as the caller so `DefaultResolver` resolves the exact
                // `/src/...` path without triggering package lookup.
                return self.files.resolve_module_name(
                    &source_path(&path),
                    "/index.ts",
                    mode,
                    None,
                );
            }
            Ok(Some(Target::Package { package, subpath })) => {
                tried_package = Some(package);
                self.resolve_package(package, &subpath, mode)?
            }
            Ok(None) => unresolved_module(),
            // A forbidden subpath of a declared library must fail rather than fall through to types.
            Err(_) => return Ok(unresolved_module()),
        };
        if is_typed(&implementation.0) {
            return Ok(implementation);
        }
        let (package_name, subpath) = parse_package_name(name);
        let subpath = if subpath.is_empty() { ".".into() } else { format!("./{subpath}") };
        let mut lookup_names = vec![name];
        if let Some(package) = tried_package {
            let real_name = self.graph.packages[package].name.as_str();
            if real_name != package_name {
                lookup_names.push(real_name);
            }
        }
        for lookup_name in lookup_names {
            for package in self.types_packages(importer, lookup_name, tried_package.is_some()) {
                if Some(package) == tried_package {
                    continue;
                }
                let types = self.resolve_package(package, &subpath, mode)?;
                if is_typed(&types.0) {
                    return Ok(types);
                }
            }
        }
        Ok(implementation)
    }

    /// Resolves a package's public `subpath`: declared exports first, then its `package.json`.
    fn resolve_package(&self, package: usize, subpath: &str, mode: ResolutionMode) -> Resolved {
        let path = package_path(&self.graph, package);
        let NpmPackage { name, exports, .. } = &self.graph.packages[package];
        let specifier = match exports.get(subpath) {
            Some(file) if !is_safe_package_subpath(file) => return Ok(unresolved_module()),
            Some(file) => format!("{path}/{file}"),
            None => format!("{name}{}", &subpath[1..]),
        };
        // Anchor inside `/npm/<n>/node_modules/<name>/package.json` so tsrs applies that
        // package's own `exports` and `types` fields in isolation.
        let resolved =
            self.files.resolve_module_name(&specifier, &format!("{path}/package.json"), mode, None)?;
        if resolved.0.is_resolved()
            && !self.can_import(Node::Package(package), resolved.0.resolved_file_name)
        {
            return Ok(unresolved_module());
        }
        Ok(resolved)
    }

    /// Candidate packages that may declare types for `name` from `importer`, in priority order:
    /// direct `@types/*`, direct `<name>`, then `@types/*` reachable from `importer`'s `types`
    /// (or, for an npm package when `allow_reaching_types` is set, from the `types` of libraries
    /// whose package dependency graph reaches `importer`, preferring `self.checked`).
    fn types_packages(&self, importer: Node, name: &str, allow_reaching_types: bool) -> Vec<usize> {
        let (name, _) = parse_package_name(name);
        let types_name = get_types_package_name(name);
        let mut candidates = Vec::new();
        let mut push = |package: usize| {
            if !candidates.contains(&package) {
                candidates.push(package);
            }
        };
        for lookup in [types_name.as_str(), name] {
            if let Some(package) = self.direct_package(importer, lookup) {
                push(package);
            }
        }
        match importer {
            Node::Library(library) => {
                if let Some(package) = self.library_types(library, &types_name) {
                    push(package);
                }
            }
            Node::Package(package) if allow_reaching_types => {
                for library in self.reaching_libraries(package) {
                    if let Some(types_package) = self.library_types(library, &types_name) {
                        push(types_package);
                    }
                }
            }
            Node::Package(_) => {}
        }
        candidates
    }

    fn direct_package(&self, importer: Node, name: &str) -> Option<usize> {
        let from_deps = self.graph.deps(importer).get(name).and_then(|id| self.package(id));
        let from_types = match importer {
            Node::Library(library) => {
                self.graph.libraries[library].types.get(name).and_then(|id| self.package(id))
            }
            Node::Package(package) => (self.graph.packages[package].name == name).then_some(package),
        };
        from_deps.or(from_types)
    }

    /// Searches `@types/*` packages reachable through `library`'s declared `types` packages.
    fn library_types(&self, library: usize, name: &str) -> Option<usize> {
        let roots = self.graph.libraries[library].types.values().filter_map(|id| self.package(id));
        self.find_reachable_package(roots, |package| self.graph.packages[package].name == name)
    }

    /// Libraries whose package dependency graph reaches `target`, with `self.checked` first.
    fn reaching_libraries(&self, target: usize) -> Vec<usize> {
        let order = iter::once(self.checked)
            .chain((0..self.graph.libraries.len()).filter(|&index| index != self.checked));
        order.filter(|&library| self.library_reaches_package(library, target)).collect()
    }

    /// Whether `library`'s own package dependency graph (`deps`/`types` -> `NpmPackage.deps`)
    /// reaches `target` without crossing into other libraries.
    fn library_reaches_package(&self, library: usize, target: usize) -> bool {
        let library = &self.graph.libraries[library];
        let roots =
            library.deps.values().chain(library.types.values()).filter_map(|id| self.package(id));
        self.find_reachable_package(roots, |package| package == target).is_some()
    }

    /// Searches npm packages reachable from `roots` through `NpmPackage.deps` until `matches` hits.
    fn find_reachable_package(
        &self,
        roots: impl IntoIterator<Item = usize>,
        mut matches: impl FnMut(usize) -> bool,
    ) -> Option<usize> {
        let mut queue: VecDeque<usize> = roots.into_iter().collect();
        let mut visited: HashSet<usize> = queue.iter().copied().collect();
        while let Some(package) = queue.pop_front() {
            if matches(package) {
                return Some(package);
            }
            for id in self.graph.packages[package].deps.values() {
                if let Some(dep) = self.package(id)
                    && visited.insert(dep)
                {
                    queue.push_back(dep);
                }
            }
        }
        None
    }

    fn package(&self, id: &str) -> Option<usize> {
        match self.graph.node(id)? {
            Node::Package(package) => Some(package),
            Node::Library(_) => None,
        }
    }

    /// Whether `importer` may reach `resolved_file` through a relative or package-local import.
    fn can_import(&self, importer: Node, resolved_file: &str) -> bool {
        can_import(&self.graph, importer, resolved_file)
    }

    fn resolve_for(
        &self,
        importer: Option<Node>,
        name: &str,
        mode: ResolutionMode,
        containing_file: Option<&str>,
        within: impl FnOnce() -> Resolved,
    ) -> Resolved {
        let Some(importer) = importer else {
            return within();
        };
        if is_external_module_name_relative(name) {
            if !is_relative(name) {
                return Ok(unresolved_module());
            }
            // Overridden code extensions (such as `.js` with `Loader::Text`) are never probed as
            // `.d.js.ts` by `DefaultResolver`, so redirect them to their virtual declaration.
            if let Node::Library(library) = importer
                && let Some(from) = containing_file.and_then(|file| file.strip_prefix("/src/"))
                && let Ok(Some(Target::File { library: target, path })) =
                    self.graph.resolve(library, from, name)
                && let Some(declaration) =
                    asset_declaration(&path, self.graph.libraries[target].loader(&path))
            {
                return self.files.resolve_module_name(
                    &source_path(&declaration),
                    "/index.ts",
                    mode,
                    None,
                );
            }
            let resolved = within()?;
            if resolved.0.is_resolved() && !self.can_import(importer, resolved.0.resolved_file_name)
            {
                return Ok(unresolved_module());
            }
            return Ok(resolved);
        }
        // A package's own files come first: `#imports` (including declared deps) and its name.
        if let Node::Package(package) = importer
            && let Ok(found) = within()
            && found.0.is_resolved()
            && (self.can_import(importer, found.0.resolved_file_name)
                || (name.starts_with('#')
                    && is_declared_package_dep(&self.graph, package, found.0.resolved_file_name)))
        {
            return Ok(found);
        }
        self.resolve_name(importer, name, mode)
    }
}

fn is_declared_package_dep(graph: &Graph, package: usize, resolved_file: &str) -> bool {
    let Some(Node::Package(target)) = owner(graph, resolved_file) else {
        return false;
    };
    let target_id = &graph.packages[target].id;
    graph.packages[package].deps.values().any(|id| id == target_id)
}

/// Whether `importer` may reach `resolved_file` through a relative, path-reference, or
/// package-local lookup.
pub(crate) fn can_import(graph: &Graph, importer: Node, resolved_file: &str) -> bool {
    match (importer, owner(graph, resolved_file)) {
        (Node::Library(library), Some(Node::Library(target))) if target == library => true,
        (Node::Library(library), Some(Node::Library(target))) => {
            let is_associate = graph.is_associate(target);
            let importer = &graph.libraries[library];
            let target = &graph.libraries[target];
            let Some(logical_path) = resolved_file.strip_prefix("/src/") else {
                return false;
            };
            cell(&importer.id) == cell(&target.id)
                && importer.deps.values().any(|id| *id == target.id)
                && (is_associate || is_public_file(target, logical_path))
        }
        (Node::Package(package), Some(Node::Package(target))) => target == package,
        _ => false,
    }
}

/// Whether `logical_path` is publicly exported by `target`, directly or as the declaration file of
/// a publicly exported asset or JavaScript source.
pub(crate) fn is_public_file(target: &Library, logical_path: &str) -> bool {
    if target.is_public(logical_path) {
        return true;
    }
    if let Some(asset) = declared_asset(logical_path) {
        return target.srcs.contains_key(&asset) && target.is_public(&asset);
    }
    if !is_declaration(logical_path) {
        return false;
    }
    let pairs: &[(&str, &[&str])] = &[
        (".d.ts", &[".js", ".jsx"]),
        (".d.mts", &[".mjs"]),
        (".d.cts", &[".cjs"]),
    ];
    pairs.iter().any(|(decl_ext, impl_exts)| {
        logical_path.strip_suffix(decl_ext).is_some_and(|stem| {
            impl_exts.iter().any(|ext| {
                let candidate = format!("{stem}{ext}");
                target.srcs.contains_key(&candidate) && target.is_public(&candidate)
            })
        })
    })
}

fn unresolved_module() -> (P<ResolvedModule>, Vec<DiagAndArgs>) {
    (P::new(ResolvedModule::default()), Vec::new())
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
        self.resolve_for(
            owner(&self.graph, containing_file),
            name,
            mode,
            Some(containing_file),
            || self.files.resolve_module_name(name, containing_file, mode, project),
        )
    }

    fn resolve_module_name_from_directory(
        &self,
        name: &str,
        containing_directory: &str,
        mode: ResolutionMode,
    ) -> Resolved {
        // Multi-library `/src/...` directories cannot be attributed to one library, so `None`
        // falls back to `DefaultResolver` in that case.
        self.resolve_for(
            directory_owner(&self.graph, containing_directory),
            name,
            mode,
            None,
            || self.files.resolve_module_name_from_directory(name, containing_directory, mode),
        )
    }

    fn resolve_type_reference_directive(
        &self,
        name: &str,
        containing_file: &str,
        mode: ResolutionMode,
        project: Option<&dyn ResolvedProjectReference>,
    ) -> (P<ResolvedTypeReferenceDirective>, Vec<DiagAndArgs>) {
        if is_external_module_name_relative(name) {
            let Some(importer) = owner(&self.graph, containing_file) else {
                return self
                    .files
                    .resolve_type_reference_directive(name, containing_file, mode, project);
            };
            if !is_relative(name) {
                return (P::new(ResolvedTypeReferenceDirective::default()), Vec::new());
            }
            let resolved =
                self.files.resolve_type_reference_directive(name, containing_file, mode, project);
            if resolved.0.is_resolved() && !self.can_import(importer, resolved.0.resolved_file_name)
            {
                return (P::new(ResolvedTypeReferenceDirective::default()), Vec::new());
            }
            return resolved;
        }
        // Top-level `compilerOptions.types` directives come from a synthetic root file not owned by
        // any library, so attribute them to the library being checked.
        let importer = owner(&self.graph, containing_file).unwrap_or(Node::Library(self.checked));
        for package in self.types_packages(importer, name, true) {
            let from = format!("{}/package.json", package_path(&self.graph, package));
            let resolved = self.files.resolve_type_reference_directive(name, &from, mode, project);
            if resolved.0.is_resolved()
                && self.can_import(Node::Package(package), resolved.0.resolved_file_name)
            {
                return resolved;
            }
        }
        (P::new(ResolvedTypeReferenceDirective::default()), Vec::new())
    }

    fn get_resolution_data(&self) -> P<ResolutionData> {
        self.files.get_resolution_data()
    }
}
