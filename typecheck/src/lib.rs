//! Type-checks one library with `tsrs`, the Rust port of the TypeScript compiler.
//!
//! Reads sources and npm packages directly from disk through a virtual filesystem and resolves
//! imports through [`library_graph::resolve::Graph`], avoiding any temporary `node_modules` tree.

mod files;
mod resolver;

use crate::files::{ProjectFiles, SOURCES, owner, source_path};
use crate::resolver::{GraphResolver, can_import, is_public_file};
use anyhow::{Context as _, Result, anyhow, bail};
use clap::Parser;
use library_graph::manifest::{
    Library, Loader, Mode, Platform, TypecheckSpec, VALIDATION_PASSED, extension, is_declaration,
    read_json, write_file,
};
use library_graph::resolve::{Graph, Node};
use library_graph::spec::read_typecheck_spec;
use library_graph::tsconfig::{CheckOptions, Jsx};
use serde_json::Value;
use std::collections::BTreeSet;
use std::env;
use std::path::{self, Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Once};
use tsrs_compiler::diagnosticwriter::{
    FormattingOptions, diagnostic_file, write_format_diagnostic,
};
use tsrs_compiler::{
    Program, ProgramOptions, enable_lazy_dts, get_diagnostics_of_any_program,
    new_cached_fs_compiler_host, new_program,
};
use tsrs_core::tspath::{ComparePathsOptions, get_directory_path_cow, resolve_file};
use tsrs_core::{
    CompilerOptions, Context, JsxEmit, ModuleDetectionKind, ModuleKind, ModuleResolutionKind, P,
    ScriptTarget, Tristate, bool_to_tristate,
};
use tsrs_module::new_resolver;
use tsrs_tsoptions::{get_lib_file_name, new_parsed_command_line};
use tsrs_vfs::{FS, bundled};

/// Own source files from which checking on several threads pays for creating several checkers.
const MIN_FILES_FOR_PARALLEL_CHECK: usize = 32;
const MAX_CHECKERS: i64 = 4;

/// Reports type errors in a library.
#[derive(Parser)]
struct Args {
    #[arg(long)]
    spec: PathBuf,
    #[arg(long)]
    out: PathBuf,
}

pub fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<()> {
    typecheck(&env::current_dir()?, read_typecheck_spec(&args.spec)?)?;
    write_file(&args.out, VALIDATION_PASSED)
}

/// Fails if the library has type errors. Errors in its dependencies are theirs to report.
///
/// Paths in `spec` are relative to `root`.
pub fn typecheck(root: &Path, spec: TypecheckSpec) -> Result<()> {
    static LAZY_DECLARATIONS: Once = Once::new();
    // Skips the bodies of unused declarations, which are most of `lib.dom.d.ts` and `@types/*`.
    LAZY_DECLARATIONS.call_once(enable_lazy_dts);
    let root = path::absolute(root)?;
    let TypecheckSpec { library, libraries, packages, associates, options } = spec;
    let graph = Arc::new(Graph::new(libraries, packages, &associates)?);
    let Some(Node::Library(index)) = graph.node(&library) else {
        bail!("no library {library}");
    };
    let library = &graph.libraries[index];
    let own = typescript_sources(library);
    if own.is_empty() {
        return Ok(());
    }
    let single_threaded = bool_to_tristate(own.len() < MIN_FILES_FOR_PARALLEL_CHECK);
    // Only direct dependencies' public declarations (and associates' declarations) are roots so
    // private and transitive ambient globals cannot leak across libraries.
    let declarations = declaration_roots(&graph, index);
    let roots: BTreeSet<_> =
        own.into_iter().chain(declarations).map(|path| source_path(path)).collect();
    let base_options = compiler_options(&graph, library, &options)?;
    // Overlay tsrs's bundled standard-library `.d.ts` files (`lib.esnext.d.ts`, `lib.dom.d.ts`)
    // on top of the read-only project filesystem.
    let files: Arc<dyn FS> =
        Arc::new(bundled::wrap_fs(ProjectFiles::new(&root, Arc::clone(&graph), index)));
    for conditions in condition_sets(&root, &graph, &library.platforms) {
        let mut options = base_options.clone();
        options.custom_conditions = (!conditions.is_empty()).then(|| conditions.clone());
        let config = new_parsed_command_line(
            P::new(options),
            roots.iter().cloned().collect(),
            Vec::new(),
            relative_to("/"),
        );
        // Cache filesystem lookups for the duration of the check and point tsrs at its bundled libs.
        let host = new_cached_fs_compiler_host(
            "/",
            Arc::clone(&files),
            &bundled::lib_path(),
            None,
            None,
            None,
        );
        let mut program = ProgramOptions::new(P::new(config), host);
        program.single_threaded = single_threaded;
        let resolver_graph = Arc::clone(&graph);
        // Delegate bare library and package imports to `GraphResolver`, while keeping tsrs's
        // default resolver for relative paths and each package's own `package.json`.
        program.create_module_resolver = Some(Arc::new(move |options| {
            Box::new(GraphResolver {
                graph: Arc::clone(&resolver_graph),
                checked: index,
                files: new_resolver(options),
            })
        }));
        // Disable tsrs's CLI-oriented four-checker slot layout so per-file diagnostics work for `own`.
        program.canonical_diagnostics = false;
        let errors = own_errors(&graph, index, program)?;
        if !errors.is_empty() {
            if conditions.is_empty() {
                bail!("{} has type errors:\n{errors}", library.id);
            }
            bail!(
                "{} has type errors (conditions: {}):\n{errors}",
                library.id,
                conditions.join(", ")
            );
        }
    }
    Ok(())
}

fn declaration_roots<'a>(graph: &'a Graph, index: usize) -> Vec<&'a String> {
    let library = &graph.libraries[index];
    let direct_deps: BTreeSet<_> = library
        .deps
        .values()
        .filter_map(|id| match graph.node(id)? {
            Node::Library(dep) if dep != index => Some(dep),
            _ => None,
        })
        .collect();
    direct_deps
        .into_iter()
        .flat_map(|dep| {
            let is_associate = graph.is_associate(dep);
            let dep = &graph.libraries[dep];
            dep.srcs.keys().filter(move |path| {
                is_declaration(path) && (is_associate || is_public_file(dep, path))
            })
        })
        .collect()
}

/// Distinct `(platform, mode)` export conditions referenced by packages in `graph`.
fn condition_sets(root: &Path, graph: &Graph, platforms: &[Platform]) -> Vec<Vec<String>> {
    let used = package_conditions(root, graph);
    let platforms = if platforms.is_empty() { &[Platform::Neutral] } else { platforms };
    let mut sets = BTreeSet::new();
    for &platform in platforms {
        let platform = match platform {
            Platform::Browser => Some("browser"),
            Platform::Node => Some("node"),
            Platform::Neutral => None,
        };
        for mode in Mode::ALL {
            let conditions: Vec<String> = platform
                .into_iter()
                .chain([mode.node_env()])
                .filter(|condition| used.contains(condition))
                .map(str::to_string)
                .collect();
            sets.insert(conditions);
        }
    }
    sets.into_iter().collect()
}

fn package_conditions(root: &Path, graph: &Graph) -> BTreeSet<&'static str> {
    const KNOWN: [&str; 4] = ["browser", "node", "development", "production"];
    let mut found = BTreeSet::new();
    for package in &graph.packages {
        let path = root.join(&package.directory).join("package.json");
        let Ok(manifest) = read_json::<Value>(&path) else {
            continue;
        };
        for field in ["exports", "imports"] {
            collect_condition_keys(&manifest[field], &KNOWN, &mut found);
        }
    }
    found
}

fn collect_condition_keys(
    value: &Value,
    known: &[&'static str; 4],
    found: &mut BTreeSet<&'static str>,
) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if let Some(&condition) = known.iter().find(|&&name| name == key) {
                    found.insert(condition);
                }
                collect_condition_keys(child, known, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_condition_keys(item, known, found);
            }
        }
        _ => {}
    }
}

fn typescript_sources(library: &Library) -> Vec<&String> {
    let sources = library.srcs.keys().filter(|path| library.loader(path) == Loader::Code);
    sources.filter(|path| matches!(extension(path), "ts" | "tsx" | "mts" | "cts")).collect()
}

/// Errors in the library's files, and errors about the configuration, which name no file.
fn own_errors(graph: &Graph, checked: usize, program: ProgramOptions) -> Result<String> {
    let library = &graph.libraries[checked];
    let context = Context::background();
    let program = new_program(&context, program).map_err(|error| anyhow!("{error:?}"))?;
    let mut errors = reference_path_errors(graph, checked, program);
    let paths: BTreeSet<_> = library.srcs.keys().map(|path| source_path(path)).collect();
    // Pass only this library's source files so dependencies are parsed for types but not checked.
    let own: Vec<_> = paths.iter().filter_map(|path| program.get_source_file(path)).collect();
    let mut is_checked = false;
    let diagnostics = get_diagnostics_of_any_program(
        &context,
        program,
        Some(&own),
        false,
        &mut |context, file| program.get_bind_diagnostics(context, file),
        &mut |context, file| {
            // Checkers remember what they checked, so the first call checks every file, each on
            // its checker's thread, and the calls only read the results.
            if !is_checked {
                is_checked = true;
                program.for_each_checker_group(context, &own, |checker, _, file| {
                    program.get_semantic_diagnostics_with_checker(context, checker, file);
                });
            }
            program.get_semantic_diagnostics(context, file)
        },
    );
    // Format paths relative to `/src` so error locations match repo-relative logical paths.
    let format =
        FormattingOptions { compare_paths_options: relative_to(SOURCES), new_line: "\n".into() };
    let mut formatted = Vec::new();
    for diagnostic in diagnostics {
        // Keep fileless diagnostics (such as invalid `compilerOptions`) alongside own-file errors.
        if diagnostic_file(diagnostic).is_none_or(|file| paths.contains(file.file_name())) {
            write_format_diagnostic(&mut formatted, diagnostic, &format);
        }
    }
    errors.push_str(&String::from_utf8(formatted).context("error messages are not UTF-8")?);
    Ok(errors)
}

/// Rejects triple-slash path references that bypass `GraphResolver` into private, cross-cell, or
/// sibling package files, since `tsrs` resolves them directly through the filesystem.
fn reference_path_errors(graph: &Graph, checked: usize, program: &Program) -> String {
    const EXTENSIONS: [&str; 13] = [
        "", ".ts", ".tsx", ".d.ts", ".mts", ".cts", ".d.mts", ".d.cts", ".js", ".jsx", ".mjs",
        ".cjs", ".json",
    ];
    let mut errors = String::new();
    for &file in program.get_source_files() {
        let importer = match owner(graph, file.file_name()) {
            Some(Node::Library(index)) if index == checked => Node::Library(index),
            Some(Node::Package(package)) => Node::Package(package),
            _ => continue,
        };
        let directory = get_directory_path_cow(file.file_name());
        for reference in file.referenced_files() {
            let base = resolve_file(&directory, &reference.file_name);
            let target = EXTENSIONS
                .iter()
                .map(|suffix| format!("{base}{suffix}"))
                .find(|candidate| program.get_source_file(candidate).is_some());
            if let Some(target) = target
                && !can_import(graph, importer, &target)
            {
                let from = file.file_name().strip_prefix("/src/").unwrap_or(file.file_name());
                errors.push_str(&format!("{from}: forbidden reference path '{}'\n", reference.file_name));
            }
        }
    }
    errors
}

fn relative_to(directory: &str) -> ComparePathsOptions {
    ComparePathsOptions { use_case_sensitive_file_names: true, current_directory: directory.into() }
}

/// The library's options, and settings that match how the runner compiles and resolves modules.
fn compiler_options(
    graph: &Graph,
    library: &Library,
    check: &CheckOptions,
) -> Result<CompilerOptions> {
    let emit = &library.tsconfig;
    let lib = check.lib.iter().map(|name| {
        get_lib_file_name(name).with_context(|| format!("unknown standard library `{name}`"))
    });
    // Only the declared `@types/*` packages are ambient, using each package's real name so
    // aliased entries still resolve.
    let types: BTreeSet<_> = library
        .types
        .values()
        .filter_map(|id| match graph.node(id)? {
            Node::Package(package) => graph.packages[package].name.strip_prefix("@types/"),
            Node::Library(_) => None,
        })
        .collect();
    Ok(CompilerOptions {
        jsx: match emit.jsx {
            Jsx::ReactJsx => JsxEmit::REACT_JSX,
            Jsx::ReactJsxdev => JsxEmit::REACT_JSX_DEV,
            Jsx::React => JsxEmit::REACT,
            Jsx::Preserve => JsxEmit::PRESERVE,
        },
        jsx_import_source: emit.jsx_import_source.clone().unwrap_or_default(),
        jsx_factory: emit.jsx_factory.clone().unwrap_or_default(),
        jsx_fragment_factory: emit.jsx_fragment_factory.clone().unwrap_or_default(),
        experimental_decorators: bool_to_tristate(emit.experimental_decorators),
        emit_decorator_metadata: bool_to_tristate(emit.emit_decorator_metadata),
        use_define_for_class_fields: bool_to_tristate(emit.defines_class_fields()),
        verbatim_module_syntax: bool_to_tristate(emit.verbatim_module_syntax),
        strict: bool_to_tristate(emit.is_strict()),
        target: emit.target.as_deref().map_or(Ok(ScriptTarget::ES_NEXT), script_target)?,
        lib: Some(lib.collect::<Result<_>>()?),
        no_unchecked_indexed_access: bool_to_tristate(check.no_unchecked_indexed_access),
        exact_optional_property_types: bool_to_tristate(check.exact_optional_property_types),
        no_unchecked_side_effect_imports: bool_to_tristate(
            check.no_unchecked_side_effect_imports.unwrap_or(true),
        ),
        erasable_syntax_only: bool_to_tristate(check.erasable_syntax_only),
        isolated_declarations: bool_to_tristate(check.isolated_declarations),
        // `isolated_declarations` requires `declaration` and excludes `allow_js`.
        declaration: bool_to_tristate(check.isolated_declarations),
        allow_js: bool_to_tristate(!check.isolated_declarations),
        types: Some(types.into_iter().map(str::to_string).collect()),
        // Files are compiled one at a time, always as modules.
        isolated_modules: Tristate::True,
        module_detection: ModuleDetectionKind::Force,
        module: ModuleKind::ES_NEXT,
        module_resolution: ModuleResolutionKind::BUNDLER,
        resolve_json_module: Tristate::True,
        allow_importing_ts_extensions: Tristate::True,
        allow_arbitrary_extensions: Tristate::True,
        // Only `own` files are passed for diagnostics, so own `.d.ts` files are checked while
        // dependency and standard-library declarations remain unchecked.
        skip_lib_check: Tristate::False,
        no_emit: Tristate::True,
        checkers: Some(MAX_CHECKERS),
        ..CompilerOptions::default()
    })
}

fn script_target(name: &str) -> Result<ScriptTarget> {
    if name == "esnext" {
        return Ok(ScriptTarget::ES_NEXT);
    }
    let year = name.strip_prefix("es").and_then(|year| year.parse::<i32>().ok());
    let year = year.with_context(|| format!("unknown target `{name}`"))?;
    // Editions are numbered consecutively from ES2015.
    Ok(ScriptTarget(year - 2015 + ScriptTarget::ES2015.0))
}
