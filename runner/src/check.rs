//! Checks a library's imports against its declared dependencies without reading their files.

use crate::compile::{Content, Imports as CompileImports, Purpose, compile_library, parse_imports};
use crate::css;
use crate::link::is_runtime_helper;
use crate::manifest::{
    CheckSpec, Library, Loader, Mode, Platform, is_declaration, matches_virtual,
};
use crate::plugin::Registry;
use crate::resolve::{Graph, Target, is_relative, split_specifier};
use anyhow::{Context, Result, ensure};
use nodejs_built_in_modules::is_nodejs_builtin_module;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::Path;

/// Fails on undeclared, private, unused, or platform-incompatible imports.
///
/// An import that only names types may also come from `types` or from an ambient declaration.
pub fn check(root: &Path, spec: CheckSpec, registry: &Registry) -> Result<()> {
    let CheckSpec { library, associates, allow_node_builtins, mut libraries, packages } = spec;
    let id = library.id.clone();
    let Collected { imports, ambient_modules, files } =
        collect_imports(root, &library, registry).with_context(|| id.clone())?;
    libraries.insert(0, library);
    let graph = Graph::new(libraries, packages, &associates)?;
    let library = &graph.libraries[0];
    let mut used = HashSet::new();
    let mut problems = Vec::new();
    for ((path, specifier), import) in &imports {
        if is_nodejs_builtin_module(specifier) {
            let is_missing = |platform: &Platform| *platform != Platform::Node;
            if import.is_runtime && !allow_node_builtins && library.platforms.iter().any(is_missing)
            {
                problems.push(format!("{path}: `{specifier}` only exists in Node"));
            }
            continue;
        }
        // CSS treats `button.css` as relative, so that is tried before package names.
        let relative = import.is_css.then(|| graph.resolve(0, path, &format!("./{specifier}")));
        let resolved = match relative {
            Some(Ok(Some(target))) => Ok(Some(target)),
            _ => graph.resolve(0, path, specifier),
        };
        let resolved = match resolved {
            Ok(None) if !import.is_runtime => resolve_declaration(&graph, path, specifier),
            resolved => resolved,
        };
        match resolved {
            Ok(Some(target)) => {
                used.insert(graph.target_id(&target).to_string());
            }
            Ok(None) if import.is_runtime => {
                problems.push(format!("{path}: `{specifier}` is not provided by `deps`"));
            }
            Ok(None) if !has_types(library, &ambient_modules, specifier) => {
                problems.push(format!(
                    "{path}: the types of `{specifier}` are not provided by `deps` or `types`"
                ));
            }
            Ok(None) => {}
            Err(error) => problems.push(format!("{path}: {error:#}")),
        }
    }
    for (path, url) in &files {
        let url = if is_relative(url) { url } else { &format!("./{url}") };
        if let Ok(Some(target)) = graph.resolve(0, path, url) {
            used.insert(graph.target_id(&target).to_string());
        }
    }
    let kept = library.keep_deps.iter().collect::<HashSet<_>>();
    for (name, dependency) in &library.deps {
        if !used.contains(dependency) && !kept.contains(dependency) {
            problems.push(format!(
                "dep `{name}` is never imported; remove it or list it in `keep_deps`"
            ));
        }
    }
    ensure!(problems.is_empty(), "{id}:\n  {}", problems.join("\n  "));
    Ok(())
}

/// The `.d.ts` file behind a relative import, which only imports of types may name.
fn resolve_declaration(graph: &Graph, path: &str, specifier: &str) -> Result<Option<Target>> {
    if !is_relative(specifier) {
        return Ok(None);
    }
    let extensions = [".js", ".mjs", ".cjs"];
    let stem = extensions.iter().find_map(|extension| specifier.strip_suffix(extension));
    let stem = stem.unwrap_or(specifier);
    for suffix in [".d.ts", ".d.mts", ".d.cts", "/index.d.ts"] {
        if let Some(target) = graph.resolve(0, path, &format!("{stem}{suffix}"))? {
            return Ok(Some(target));
        }
    }
    Ok(None)
}

/// Whether a package in `types` or an ambient declaration describes the module `specifier`.
fn has_types(library: &Library, ambient_modules: &BTreeSet<String>, specifier: &str) -> bool {
    let (name, _) = split_specifier(specifier);
    let types_name = format!("@types/{}", name.trim_start_matches('@').replace('/', "__"));
    library.types.contains_key(name)
        || library.types.contains_key(&types_name)
        || ambient_modules.iter().any(|module| match module.split_once('*') {
            Some((start, end)) => specifier.starts_with(start) && specifier.ends_with(end),
            None => module == specifier,
        })
}

#[derive(Default)]
struct Import {
    /// Still present after types are stripped.
    is_runtime: bool,
    is_css: bool,
}

/// Path of the importing module and specifier.
type Imports = BTreeMap<(String, String), Import>;

struct Collected {
    imports: Imports,
    ambient_modules: BTreeSet<String>,
    /// Module and file in each `new URL("…", import.meta.url)`.
    files: BTreeSet<(String, String)>,
}

/// Collects imports from both compiled modes, and those that only name types from the code that
/// plugins produced, together with the library's ambient modules.
///
/// The original sources are not parsed, as plugins may load files in a syntax of their own.
fn collect_imports(root: &Path, library: &Library, registry: &Registry) -> Result<Collected> {
    let mut found = Imports::new();
    let mut ambient_modules = BTreeSet::new();
    let mut files = BTreeSet::new();
    let is_bundle_import = |specifier: &String| matches_virtual(&library.bundle_imports, specifier);
    let is_provided_type = |specifier: &String| {
        is_bundle_import(specifier) || library.plugins.iter().any(|used| used.claims(specifier))
    };
    let declarations = library.srcs.iter().filter(|(path, _)| is_declaration(path));
    for (path, file) in declarations {
        let code = fs::read_to_string(root.join(file))?;
        let parsed = parse_imports(path, &code).with_context(|| path.clone())?;
        ambient_modules.extend(parsed.ambient_modules);
        for specifier in parsed.specifiers {
            if !is_provided_type(&specifier) {
                found.entry((path.clone(), specifier)).or_default();
            }
        }
    }
    for mode in Mode::ALL {
        let compiled = compile_library(root, library, mode, registry, Purpose::Check)?;
        for (path, module) in &compiled.modules {
            let is_css = module.loader == Loader::Css;
            let CompileImports { declared, runtime, urls } = match (module.loader, &module.content)
            {
                (Loader::Code, _) => module.imports(path).with_context(|| path.clone())?,
                (Loader::Css, Content::Text(code, _)) => {
                    let runtime = css::imports(code).with_context(|| path.clone())?;
                    CompileImports { runtime, ..Default::default() }
                }
                _ => continue,
            };
            for specifier in runtime {
                let is_provided = is_runtime_helper(&specifier)
                    || is_bundle_import(&specifier)
                    || compiled.virtual_imports.contains_key(&specifier);
                if !is_provided {
                    found.insert((path.clone(), specifier), Import { is_runtime: true, is_css });
                }
            }
            // Files that are not found may be static files of the bundle.
            files.extend(urls.into_iter().map(|url| (path.clone(), url)));
            for specifier in declared {
                if !is_provided_type(&specifier) {
                    found.entry((path.clone(), specifier)).or_default();
                }
            }
        }
    }
    Ok(Collected { imports: found, ambient_modules, files })
}
