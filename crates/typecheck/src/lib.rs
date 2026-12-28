//! Type-checks one library with `tsrs`, the Rust port of the TypeScript compiler.
//!
//! Reads sources and npm packages directly from disk through a virtual filesystem and resolves
//! imports through [`library_graph::resolve::Graph`], avoiding any temporary `node_modules` tree.

mod files;
mod resolver;

use crate::files::{ASSETS, ProjectFiles, SOURCES, source_path};
use crate::resolver::GraphResolver;
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use clap::Parser;
use library_graph::manifest::{
    Library, Loader, TsConfig, TypecheckSpec, VALIDATION_PASSED, extension, is_declaration,
    read_json, write_file,
};
use library_graph::resolve::{Graph, Node};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use tsrs_compiler::diagnosticwriter::{
    FormattingOptions, diagnostic_file, write_format_diagnostic,
};
use tsrs_compiler::{
    ProgramOptions, get_diagnostics_of_any_program, new_cached_fs_compiler_host, new_program,
};
use tsrs_core::tspath::{ComparePathsOptions, to_path};
use tsrs_core::{Context, P};
use tsrs_module::new_resolver;
use tsrs_tsoptions::{
    ParseConfigHost, ParsedCommandLine, parse_config_file_text_to_json,
    parse_json_config_file_content,
};
use tsrs_vfs::{FS, bundled};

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
    typecheck(&env::current_dir()?, read_json(&args.spec)?)?;
    write_file(&args.out, VALIDATION_PASSED)
}

/// Fails if the library has type errors. Errors in its dependencies are theirs to report.
///
/// Paths in `spec` are relative to `root`.
pub fn typecheck(root: &Path, spec: TypecheckSpec) -> Result<()> {
    let TypecheckSpec { library, libraries, packages, types, options } = spec;
    let graph = Arc::new(Graph::new(libraries, packages, &[])?);
    let Some(Node::Library(index)) = graph.node(&library) else {
        bail!("no library {library}");
    };
    let library = &graph.libraries[index];
    // Overlay tsrs's bundled standard-library `.d.ts` files (`lib.esnext.d.ts`, `lib.dom.d.ts`)
    // on top of the read-only project filesystem.
    let files: Arc<dyn FS> =
        Arc::new(bundled::wrap_fs(ProjectFiles::new(root, Arc::clone(&graph))));
    let config = parse_config(&tsconfig(&graph, library, &types, options), Arc::clone(&files))?;
    // Cache filesystem lookups for the duration of the check and point tsrs at its bundled libs.
    let host = new_cached_fs_compiler_host("/", files, &bundled::lib_path(), None, None, None);
    let mut program = ProgramOptions::new(P::new(config), host);
    let types = Arc::new(types);
    let resolver_graph = Arc::clone(&graph);
    // Delegate bare library and package imports to `GraphResolver`, while keeping tsrs's
    // default resolver for relative paths and each package's own `package.json`.
    program.create_module_resolver = Some(Arc::new(move |options| {
        Box::new(GraphResolver {
            graph: Arc::clone(&resolver_graph),
            types: Arc::clone(&types),
            files: new_resolver(options),
        })
    }));
    // Disable tsrs's CLI-oriented four-checker slot layout so per-file diagnostics work for `own`.
    program.canonical_diagnostics = false;
    let errors = own_errors(library, program)?;
    ensure!(errors.is_empty(), "{} has type errors:\n{errors}", library.id);
    Ok(())
}

/// Errors in the library's files, and errors about the configuration, which name no file.
fn own_errors(library: &Library, program: ProgramOptions) -> Result<String> {
    let context = Context::background();
    let program = new_program(&context, program).map_err(|error| anyhow!("{error:?}"))?;
    let paths: BTreeSet<_> = library.srcs.keys().map(|path| source_path(path)).collect();
    // Pass only this library's source files so dependencies are parsed for types but not checked.
    let own: Vec<_> = paths.iter().filter_map(|path| program.get_source_file(path)).collect();
    let diagnostics = get_diagnostics_of_any_program(
        &context,
        program,
        Some(&own),
        false,
        &mut |context, file| program.get_bind_diagnostics(context, file),
        &mut |context, file| program.get_semantic_diagnostics(context, file),
    );
    // Format paths relative to `/src` so error locations match repo-relative logical paths.
    let format = FormattingOptions {
        compare_paths_options: ComparePathsOptions {
            use_case_sensitive_file_names: true,
            current_directory: SOURCES.into(),
        },
        new_line: "\n".into(),
    };
    let mut errors = Vec::new();
    for diagnostic in diagnostics {
        // Keep fileless diagnostics (such as invalid `compilerOptions`) alongside own-file errors.
        if diagnostic_file(diagnostic).is_none_or(|file| paths.contains(file.file_name())) {
            write_format_diagnostic(&mut errors, diagnostic, &format);
        }
    }
    String::from_utf8(errors).context("error messages are not UTF-8")
}

/// Adapts our virtual filesystem so `tsrs_tsoptions` can parse the synthesized `/tsconfig.json`.
struct ConfigHost(Arc<dyn FS>);

impl ParseConfigHost for ConfigHost {
    fn fs(&self) -> &dyn FS {
        &*self.0
    }

    fn get_current_directory(&self) -> &str {
        "/"
    }
}

/// Parses the synthesized in-memory `tsconfig.json` into a `tsrs` command-line configuration.
fn parse_config(tsconfig: &Value, files: Arc<dyn FS>) -> Result<ParsedCommandLine> {
    let name = "/tsconfig.json";
    let (json, errors) =
        parse_config_file_text_to_json(name, to_path(name, "/", true), &tsconfig.to_string());
    ensure!(errors.is_empty(), "invalid `compilerOptions`: {tsconfig}");
    Ok(parse_json_config_file_content(json, &ConfigHost(files), "/", None, name, &[], None))
}

/// Synthesizes a `tsconfig.json` covering this library's TypeScript sources, ambient declarations
/// across the graph, and virtual asset module declarations.
fn tsconfig(
    graph: &Graph,
    library: &Library,
    types: &BTreeMap<String, String>,
    extra: Map<String, Value>,
) -> Value {
    let own = library.srcs.keys().filter(|path| library.loader(path) == Loader::Code);
    let own = own.filter(|path| matches!(extension(path), "ts" | "tsx" | "mts" | "cts"));
    // Include ambient `.d.ts` files from dependencies so global augmentations remain visible.
    let declarations = graph.libraries.iter().flat_map(|library| library.srcs.keys());
    let declarations = declarations.filter(|path| is_declaration(path));
    let files: BTreeSet<_> = own.chain(declarations).map(|path| source_path(path)).collect();
    let files: Vec<_> = files.into_iter().chain([ASSETS.to_string()]).collect();
    let mut options = compiler_options(&library.tsconfig);
    // Pin `compilerOptions.types` to the declared `@types/*` deps so ambient types stay explicit.
    let types = types.keys().filter_map(|name| name.strip_prefix("@types/"));
    options["types"] = types.collect();
    for (name, value) in extra {
        options[name] = value;
    }
    json!({"compilerOptions": options, "files": files})
}

/// Settings that match how the runner compiles and resolves modules.
fn compiler_options(tsconfig: &TsConfig) -> Value {
    let mut options = json!({
        "strict": true,
        "noEmit": true,
        "skipLibCheck": true,
        "target": "esnext",
        "lib": ["esnext", "dom", "dom.iterable"],
        "module": "esnext",
        "moduleResolution": "bundler",
        "resolveJsonModule": true,
        "allowJs": true,
        "allowImportingTsExtensions": true,
        // Modules are compiled one at a time.
        "isolatedModules": true,
        "jsx": if tsconfig.jsx_factory.is_some() { "react" } else { "react-jsx" },
    });
    let set = [
        ("jsxImportSource", &tsconfig.jsx_import_source),
        ("jsxFactory", &tsconfig.jsx_factory),
        ("jsxFragmentFactory", &tsconfig.jsx_fragment_factory),
    ];
    for (name, value) in set {
        if let Some(value) = value {
            options[name] = json!(value);
        }
    }
    if tsconfig.experimental_decorators {
        options["experimentalDecorators"] = json!(true);
    }
    options
}
