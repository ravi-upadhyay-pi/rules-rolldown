//! Checks a library's imports against its declared dependencies without reading their files.

use crate::compile::{Content, compile_library, imports};
use crate::css;
use crate::link::is_runtime_helper;
use crate::manifest::{CheckSpec, Library, Loader, Mode, Platform};
use crate::plugin::Registry;
use crate::resolve::Graph;
use anyhow::{Context, Result, ensure};
use nodejs_built_in_modules::is_nodejs_builtin_module;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::Path;

/// Fails on undeclared, private, unused, or platform-incompatible imports.
///
/// Type-only imports count as using a dependency but are not required to resolve.
pub fn check(root: &Path, spec: CheckSpec, registry: &Registry) -> Result<()> {
    let CheckSpec { library, mut libraries, packages } = spec;
    let id = library.id.clone();
    let imports = collect_imports(root, &library, registry).with_context(|| id.clone())?;
    libraries.insert(0, library);
    let graph = Graph::new(libraries, packages, &[])?;
    let library = &graph.libraries[0];
    let mut used = HashSet::new();
    let mut problems = Vec::new();
    for ((path, specifier), import) in &imports {
        if is_nodejs_builtin_module(specifier) {
            if library.platforms.iter().any(|platform| *platform != Platform::Node) {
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
        match resolved {
            Ok(Some(target)) => {
                used.insert(graph.target_id(&target).to_string());
            }
            Ok(None) if import.is_runtime => {
                problems.push(format!("{path}: `{specifier}` is not provided by `deps`"));
            }
            Err(error) if import.is_runtime => problems.push(format!("{path}: {error:#}")),
            _ => {}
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

#[derive(Default)]
struct Import {
    /// Still present after types are stripped.
    is_runtime: bool,
    is_css: bool,
}

type Imports = BTreeMap<(String, String), Import>;

/// Collects imports from the original sources and from both compiled modes.
fn collect_imports(root: &Path, library: &Library, registry: &Registry) -> Result<Imports> {
    let mut found = Imports::new();
    for (path, file) in &library.srcs {
        if library.loader(path) == Loader::Code {
            let code = fs::read_to_string(root.join(file))?;
            for specifier in imports(path, &code).with_context(|| path.clone())? {
                found.entry((path.clone(), specifier)).or_default();
            }
        }
    }
    for mode in Mode::ALL {
        let compiled = compile_library(root, library, mode, registry)?;
        for (path, module) in &compiled.modules {
            let Content::Text(code, _) = &module.content else {
                continue;
            };
            let is_css = module.loader == Loader::Css;
            let specifiers = match module.loader {
                Loader::Code => imports(&format!("{path}.mjs"), code)?,
                Loader::Css => css::imports(code).with_context(|| path.clone())?,
                _ => BTreeSet::new(),
            };
            for specifier in specifiers {
                let is_provided = is_runtime_helper(&specifier)
                    || library.bundle_imports.contains(&specifier)
                    || compiled.virtual_imports.contains_key(&specifier);
                if !is_provided {
                    found.insert((path.clone(), specifier), Import { is_runtime: true, is_css });
                }
            }
        }
    }
    Ok(found)
}
