//! Compiles a library one module at a time.
//!
//! The same code runs for `prebundle = True`, which writes the result to a directory, and for
//! raw libraries, which keep it in memory during the link. Imports are never rewritten or
//! followed, so both forms produce the same modules and upstream files are not needed.

use crate::manifest::{Library, Loader, Mode, extension, is_declaration, read_json, write_file};
use crate::plugin::{Collected, LibraryPlugin, Module, Registry};
use crate::plugins::library_plugins;
use crate::tsconfig::{EmitOptions, Jsx};
use anyhow::{Context, Result, anyhow, bail, ensure};
use fast_glob::glob_match;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    CallExpression, ExportAllDeclaration, ExportFromDeclaration, Expression, ImportDeclaration,
    ImportExpression, Program,
};
use oxc_ast_visit::{Visit, walk};
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use oxc_transformer::{DecoratorOptions, JsxOptions, JsxRuntime, TransformOptions, Transformer};
use oxc_transformer_plugins::{ReplaceGlobalDefines, ReplaceGlobalDefinesConfig};
use rolldown_sourcemap::SourceMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

/// A library ready to link. Files with binary loaders stay on disk.
#[derive(Debug, Default)]
pub struct Compiled {
    pub modules: BTreeMap<String, CompiledModule>,
    /// Import specifier to virtual module name.
    pub virtual_imports: BTreeMap<String, String>,
    pub collected: BTreeMap<String, Collected>,
}

#[derive(Clone, Debug)]
pub struct CompiledModule {
    pub loader: Loader,
    pub content: Content,
}

#[derive(Clone, Debug)]
pub enum Content {
    Text(String, Option<Box<SourceMap>>),
    File(PathBuf),
}

/// Shape of `index.json` inside a compiled directory.
#[derive(Deserialize, Serialize)]
struct Index {
    modules: BTreeMap<String, IndexedModule>,
    virtual_imports: BTreeMap<String, String>,
    collected: BTreeMap<String, Vec<(String, Value)>>,
}

#[derive(Deserialize, Serialize)]
struct IndexedModule {
    file: String,
    loader: Loader,
}

/// Compiles `library`, or reads it back when the build already compiled it.
pub fn load_or_compile(
    root: &Path,
    library: &Library,
    mode: Mode,
    registry: &Registry,
) -> Result<Compiled> {
    match &library.compiled {
        Some(directory) => read_compiled(&root.join(directory)),
        None => compile_library(root, library, mode, registry),
    }
    .with_context(|| library.id.clone())
}

pub fn compile_library(
    root: &Path,
    library: &Library,
    mode: Mode,
    registry: &Registry,
) -> Result<Compiled> {
    let plugins = library_plugins(registry, library, mode)?;
    check_plugins_match(library, &plugins)?;
    let mut compiled = Compiled::default();
    for (path, file) in &library.srcs {
        if is_declaration(path) {
            continue;
        }
        let module = compile_file(library, mode, &plugins, path, &root.join(file), &mut compiled)
            .with_context(|| path.clone())?;
        compiled.modules.insert(path.clone(), module);
    }
    compile_virtual_modules(library, mode, &plugins, &mut compiled)?;
    Ok(compiled)
}

/// Writes `a.mjs` for each `a.ts` plus an `index.json` describing the library.
pub fn write_compiled(compiled: &Compiled, out: &Path) -> Result<()> {
    let mut index = Index {
        modules: BTreeMap::new(),
        virtual_imports: compiled.virtual_imports.clone(),
        collected: compiled
            .collected
            .iter()
            .map(|(plugin, collected)| (plugin.clone(), collected.0.clone()))
            .collect(),
    };
    let mut files = BTreeSet::new();
    for (path, module) in &compiled.modules {
        let relative = path.replace(':', "_");
        let file = match module.loader {
            Loader::Code => {
                Path::new(&relative).with_extension("mjs").to_string_lossy().into_owned()
            }
            _ => relative,
        };
        ensure!(files.insert(file.clone()), "two sources compile to {file}");
        match &module.content {
            Content::Text(code, map) => {
                write_file(&out.join(&file), code)?;
                if let Some(map) = map {
                    write_file(&out.join(format!("{file}.map")), map.to_json_string())?;
                }
            }
            Content::File(source) => write_file(&out.join(&file), fs::read(source)?)?,
        }
        let loader = module.loader;
        index.modules.insert(path.clone(), IndexedModule { file, loader });
    }
    write_file(&out.join("index.json"), serde_json::to_string_pretty(&index)?)
}

fn read_compiled(directory: &Path) -> Result<Compiled> {
    let index: Index = read_json(&directory.join("index.json"))?;
    let mut compiled = Compiled {
        virtual_imports: index.virtual_imports,
        collected: index
            .collected
            .into_iter()
            .map(|(plugin, collected)| (plugin, Collected(collected)))
            .collect(),
        ..Default::default()
    };
    for (path, IndexedModule { file, loader }) in index.modules {
        let file = directory.join(file);
        let content = if is_text(loader) {
            let map = fs::read_to_string(format!("{}.map", file.display())).ok();
            let map = map.map(|json| parse_map(&json)).transpose()?;
            Content::Text(fs::read_to_string(&file)?, map)
        } else {
            Content::File(file)
        };
        compiled.modules.insert(path, CompiledModule { loader, content });
    }
    Ok(compiled)
}

fn parse_map(json: &str) -> Result<Box<SourceMap>> {
    let map = serde_json::from_str(json)?;
    SourceMap::from_json(map).map(Box::new).map_err(|error| anyhow!("invalid source map: {error}"))
}

fn is_text(loader: Loader) -> bool {
    !matches!(loader, Loader::DataUrl | Loader::Url)
}

type NamedPlugins = [(String, Box<dyn LibraryPlugin>)];

/// Compares patterns with the declared files, so tree-shaking never causes a failure.
fn check_plugins_match(library: &Library, plugins: &NamedPlugins) -> Result<()> {
    for (name, plugin) in plugins {
        let patterns = plugin.files();
        ensure!(
            patterns.is_empty() || library.srcs.keys().any(|path| matches_any(&patterns, path)),
            "plugin `{name}` matches none of this library's files (patterns {patterns:?})"
        );
    }
    Ok(())
}

fn matches_any(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|pattern| glob_match(pattern, path))
}

fn compile_file(
    library: &Library,
    mode: Mode,
    plugins: &NamedPlugins,
    path: &str,
    file: &Path,
    compiled: &mut Compiled,
) -> Result<CompiledModule> {
    let matching: Vec<_> =
        plugins.iter().filter(|(_, plugin)| matches_any(&plugin.files(), path)).collect();
    for (_, plugin) in &matching {
        if let Some(code) = plugin.load(path)? {
            let module = Module { path: path.into(), code };
            return compile_text(library, mode, &matching, module, Loader::Code, compiled);
        }
    }
    let loader = library.loader(path);
    if !is_text(loader) {
        let content = Content::File(file.to_path_buf());
        return Ok(CompiledModule { loader, content });
    }
    let code = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let module = Module { path: path.into(), code };
    compile_text(library, mode, &matching, module, loader, compiled)
}

fn compile_text(
    library: &Library,
    mode: Mode,
    plugins: &[&(String, Box<dyn LibraryPlugin>)],
    mut module: Module,
    loader: Loader,
    compiled: &mut Compiled,
) -> Result<CompiledModule> {
    for (name, plugin) in plugins {
        plugin.transform(&mut module).with_context(|| format!("plugin `{name}`"))?;
        if let Some(value) = plugin.collect(&module)? {
            let collected = compiled.collected.entry(name.clone()).or_default();
            collected.0.push((module.path.clone(), value));
        }
    }
    let content = match loader {
        Loader::Code => {
            let (code, map) = compile_code(&library.tsconfig, &library.define, mode, &module)?;
            Content::Text(code, map)
        }
        _ => Content::Text(module.code, None),
    };
    Ok(CompiledModule { loader, content })
}

/// Compiles virtual modules claimed by plugins, including ones imported by other virtual modules.
fn compile_virtual_modules(
    library: &Library,
    mode: Mode,
    plugins: &NamedPlugins,
    compiled: &mut Compiled,
) -> Result<()> {
    if plugins.is_empty() {
        return Ok(());
    }
    let mut pending: Vec<String> = compiled.modules.keys().cloned().collect();
    while let Some(path) = pending.pop() {
        let module = &compiled.modules[&path];
        let (Loader::Code, Content::Text(code, _)) = (module.loader, &module.content) else {
            continue;
        };
        for specifier in imports(&path, code)? {
            let Some((name, plugin)) = claim(plugins, &specifier)? else {
                continue;
            };
            ensure!(
                !library.srcs.contains_key(&name),
                "a plugin resolved `{specifier}` to the source file {name}"
            );
            if !compiled.modules.contains_key(&name) {
                let code = plugin
                    .1
                    .load(&name)?
                    .with_context(|| format!("plugin `{}` did not load `{name}`", plugin.0))?;
                let module = Module { path: name.clone(), code };
                let module =
                    compile_text(library, mode, &[plugin], module, Loader::Code, compiled)?;
                compiled.modules.insert(name.clone(), module);
                pending.push(name.clone());
            }
            compiled.virtual_imports.insert(specifier, name);
        }
    }
    Ok(())
}

type Claim<'a> = (String, &'a (String, Box<dyn LibraryPlugin>));

fn claim<'a>(plugins: &'a NamedPlugins, specifier: &str) -> Result<Option<Claim<'a>>> {
    for plugin in plugins {
        if let Some(name) = plugin.1.resolve(specifier)? {
            return Ok(Some((name, plugin)));
        }
    }
    Ok(None)
}

/// Strips types and applies `tsconfig` and `define`. Without those, plain JavaScript is unchanged.
pub fn compile_code(
    tsconfig: &EmitOptions,
    define: &BTreeMap<String, String>,
    mode: Mode,
    module: &Module,
) -> Result<(String, Option<Box<SourceMap>>)> {
    let plain = matches!(extension(&module.path), "js" | "mjs" | "cjs");
    if plain && define.is_empty() && *tsconfig == EmitOptions::default() {
        return Ok((module.code.clone(), None));
    }
    let allocator = Allocator::default();
    let path = Path::new(&module.path);
    let mut program = parse(&allocator, &module.path, &module.code)?;
    let scoping = SemanticBuilder::new()
        .with_excess_capacity(2.0)
        .with_enum_eval(true)
        .build(&program)
        .semantic
        .into_scoping();
    let transformed = Transformer::new(&allocator, path, &transform_options(tsconfig, mode)?)
        .build_with_scoping(scoping, &mut program);
    if transformed.diagnostics.iter().next().is_some() {
        bail!(render(transformed.diagnostics, &module.code));
    }
    if !define.is_empty() {
        let defines: Vec<_> = define.iter().collect();
        let config = ReplaceGlobalDefinesConfig::new(&defines)
            .map_err(|errors| anyhow!("invalid `define`: {}", join(errors)))?;
        let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
        let _ = ReplaceGlobalDefines::new(&allocator, config).build(scoping, &mut program);
    }
    let options =
        CodegenOptions { source_map_path: Some(path.to_path_buf()), ..Default::default() };
    let output = Codegen::new().with_options(options).build(&program);
    Ok((output.code, output.map.map(|map| Box::new(map.into_owned()))))
}

fn transform_options(tsconfig: &EmitOptions, mode: Mode) -> Result<TransformOptions> {
    let target = tsconfig.target.as_deref().unwrap_or("esnext");
    let mut options = TransformOptions::from_target(target)
        .map_err(|error| anyhow!("invalid `target`: {error}"))?;
    options.jsx = match tsconfig.jsx {
        Jsx::Preserve => JsxOptions::disable(),
        Jsx::React => JsxOptions {
            runtime: JsxRuntime::Classic,
            pragma: tsconfig.jsx_factory.clone(),
            pragma_frag: tsconfig.jsx_fragment_factory.clone(),
            ..JsxOptions::enable()
        },
        Jsx::ReactJsx | Jsx::ReactJsxdev => JsxOptions {
            development: mode == Mode::Development || tsconfig.jsx == Jsx::ReactJsxdev,
            import_source: tsconfig.jsx_import_source.clone(),
            ..JsxOptions::enable()
        },
    };
    // Unused imports are dropped with the types, so name the ones that JSX uses.
    if let Some(factory) = &tsconfig.jsx_factory {
        options.typescript.jsx_pragma = Cow::Owned(factory.clone());
    }
    if let Some(factory) = &tsconfig.jsx_fragment_factory {
        options.typescript.jsx_pragma_frag = Cow::Owned(factory.clone());
    }
    options.typescript.only_remove_type_imports = tsconfig.verbatim_module_syntax;
    options.typescript.remove_class_fields_without_initializer = !tsconfig.defines_class_fields();
    options.assumptions.set_public_class_fields = !tsconfig.defines_class_fields();
    options.decorator = DecoratorOptions {
        legacy: tsconfig.experimental_decorators,
        emit_decorator_metadata: tsconfig.emit_decorator_metadata,
        strict_null_checks: tsconfig.is_strict(),
    };
    Ok(options)
}

fn parse<'a>(allocator: &'a Allocator, path: &str, code: &'a str) -> Result<Program<'a>> {
    let source_type = SourceType::from_path(path).unwrap_or_else(|_| SourceType::tsx());
    let parsed = Parser::new(allocator, code, source_type).parse();
    if parsed.panicked || parsed.diagnostics.iter().next().is_some() {
        bail!(render(parsed.diagnostics, code));
    }
    Ok(parsed.program)
}

fn render(
    diagnostics: impl IntoIterator<Item = oxc_diagnostics::OxcDiagnostic>,
    code: &str,
) -> String {
    let rendered = diagnostics
        .into_iter()
        .map(|diagnostic| format!("{:?}", diagnostic.with_source_code(code.to_string())));
    join(rendered)
}

fn join(items: impl IntoIterator<Item = impl Display>) -> String {
    let items: Vec<_> = items.into_iter().map(|item| item.to_string()).collect();
    items.join("\n")
}

/// Every literal specifier in `import`, `export from`, `import()`, and `require()`.
pub fn imports(path: &str, code: &str) -> Result<BTreeSet<String>> {
    let allocator = Allocator::default();
    let mut collector = ImportCollector::default();
    collector.visit_program(&parse(&allocator, path, code)?);
    Ok(collector.0)
}

#[derive(Default)]
struct ImportCollector(BTreeSet<String>);

impl<'a> Visit<'a> for ImportCollector {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.0.insert(import.source.value.to_string());
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        self.0.insert(export.source.value.to_string());
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        self.0.insert(export.source.value.to_string());
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        if let Expression::StringLiteral(source) = &import.source {
            self.0.insert(source.value.to_string());
        }
        walk::walk_import_expression(self, import);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(source) = call.common_js_require() {
            self.0.insert(source.value.to_string());
        }
        walk::walk_call_expression(self, call);
    }
}
