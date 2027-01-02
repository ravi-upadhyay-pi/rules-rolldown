//! Compiles a library one module at a time.
//!
//! The same code runs for `prebundle = True`, which writes the result to a directory, and for
//! raw libraries, which keep it in memory during the link. Imports are never rewritten or
//! followed, so both forms produce the same modules and upstream files are not needed. In both,
//! TypeScript that needs none of the library's own settings is left for Rolldown to compile.

use crate::manifest::{Library, Loader, Mode, extension, is_declaration, read_json, write_file};
use crate::plugin::{Collected, Module, Registry};
use crate::plugins::{AttachedPlugin, library_plugins};
use crate::resolve::cell_relative_path;
use crate::tsconfig::{EmitOptions, Jsx};
use anyhow::{Context, Result, anyhow, bail, ensure};
use fast_glob::glob_match;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, CallExpression, ExportAllDeclaration, ExportFromDeclaration, Expression,
    ImportDeclaration, ImportExpression, NewExpression, Program, TSExternalModuleDeclaration,
    TSImportType,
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
use std::sync::Arc;

/// A library ready to link. Files with binary loaders stay on disk.
#[derive(Debug, Default)]
pub struct Compiled {
    pub modules: BTreeMap<String, Arc<CompiledModule>>,
    /// Import specifier to virtual module name.
    pub virtual_imports: BTreeMap<String, String>,
    pub collected: BTreeMap<String, Collected>,
}

#[derive(Clone, Debug)]
pub struct CompiledModule {
    pub loader: Loader,
    pub content: Content,
    /// Whether the code is TypeScript that Rolldown compiles; see [`is_plain_typescript`].
    pub is_typescript: bool,
    /// Imports of code that was parsed; see [`CompiledModule::imports`].
    pub imports: Option<Imports>,
}

/// Every literal specifier in `import`, `export from`, `import()`, and `require()`.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Imports {
    /// Specifiers in the source after plugins changed it, including those that only name types.
    pub declared: BTreeSet<String>,
    /// Specifiers left in the compiled code.
    pub runtime: BTreeSet<String>,
    /// Files in `new URL("…", import.meta.url)`.
    pub urls: BTreeSet<String>,
}

impl CompiledModule {
    /// A module that nothing is known about besides its content.
    pub fn new(loader: Loader, content: Content) -> CompiledModule {
        CompiledModule { loader, content, is_typescript: false, imports: None }
    }

    /// The imports of a code module called `path`, which is only parsed if compiling did not.
    pub fn imports(&self, path: &str) -> Result<Imports> {
        match (&self.imports, &self.content) {
            (Some(imports), _) => Ok(imports.clone()),
            (None, Content::Text(code, _)) => {
                let ImportCollector { specifiers, urls, .. } = parse_imports(path, code)?;
                Ok(Imports { declared: specifiers.clone(), runtime: specifiers, urls })
            }
            (None, Content::File(_)) => Ok(Imports::default()),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Content {
    Text(String, Option<Box<SourceMap>>),
    File(PathBuf),
}

/// What a library is compiled for.
#[derive(Clone, Copy, Debug)]
pub enum Purpose {
    /// Reading its imports.
    Check,
    Link {
        sourcemap: bool,
    },
}

impl Purpose {
    fn has_sourcemap(self) -> bool {
        matches!(self, Purpose::Link { sourcemap: true })
    }

    fn emit_code(self) -> bool {
        !matches!(self, Purpose::Check)
    }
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
    is_typescript: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    imports: Option<Imports>,
}

/// Compiles `library`, or reads it back when the build already compiled it.
pub fn load_or_compile(
    root: &Path,
    library: &Library,
    mode: Mode,
    registry: &Registry,
    purpose: Purpose,
) -> Result<Compiled> {
    match &library.compiled {
        Some(directory) => read_compiled(&root.join(directory), purpose),
        None => compile_library(root, library, mode, registry, purpose),
    }
    .with_context(|| library.id.clone())
}

pub fn compile_library(
    root: &Path,
    library: &Library,
    mode: Mode,
    registry: &Registry,
    purpose: Purpose,
) -> Result<Compiled> {
    let plugins = library_plugins(registry, library, mode)?;
    check_plugins_match(library, &plugins)?;
    let mut compiled = Compiled::default();
    for (path, file) in &library.srcs {
        if is_declaration(path) {
            continue;
        }
        let module =
            compile_file(library, mode, purpose, &plugins, path, &root.join(file), &mut compiled)
                .with_context(|| path.clone())?;
        compiled.modules.insert(path.clone(), Arc::new(module));
    }
    compile_virtual_modules(library, mode, purpose, &plugins, &mut compiled)?;
    Ok(compiled)
}

/// Compiles `library` again after its source `path` changed. Without plugins, no other module depends
/// on that.
pub fn compile_again(
    root: &Path,
    library: &Library,
    mode: Mode,
    registry: &Registry,
    purpose: Purpose,
    path: &str,
    compiled: &mut Compiled,
) -> Result<()> {
    let plugins = if library.plugins.is_empty() {
        Vec::new()
    } else {
        let active = library_plugins(registry, library, mode)?;
        let per_file =
            active.iter().all(|p| p.plugin.is_per_file() && p.used.virtual_modules.is_empty());
        if !per_file {
            *compiled = compile_library(root, library, mode, registry, purpose)?;
            return Ok(());
        }
        active
    };
    let file = root.join(&library.srcs[path]);
    let module = compile_file(library, mode, purpose, &plugins, path, &file, compiled)?;
    compiled.modules.insert(path.into(), Arc::new(module));
    Ok(())
}

/// Writes each module to an opaque file plus an `index.json` describing the library.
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
    for (slot, (path, module)) in compiled.modules.iter().enumerate() {
        let file = format!("modules/{slot}");
        match &module.content {
            Content::Text(code, map) => {
                write_file(&out.join(&file), code)?;
                if let Some(map) = map {
                    write_file(&out.join(format!("{file}.map")), map.to_json_string())?;
                }
            }
            Content::File(source) => {
                let target = out.join(&file);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(source, &target)?;
            }
        }
        let (loader, is_typescript, imports) =
            (module.loader, module.is_typescript, module.imports.clone());
        index
            .modules
            .insert(path.clone(), IndexedModule { file, loader, is_typescript, imports });
    }
    write_file(&out.join("index.json"), serde_json::to_string_pretty(&index)?)
}

pub(crate) fn read_compiled_for_check(directory: &Path) -> Result<Compiled> {
    read_compiled(directory, Purpose::Check)
}

fn read_compiled(directory: &Path, purpose: Purpose) -> Result<Compiled> {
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
    for (path, IndexedModule { file: file_name, loader, is_typescript, imports }) in index.modules {
        let file = directory.join(&file_name);
        let content = if !purpose.emit_code() && loader == Loader::Code && imports.is_some() {
            Content::Text(String::new(), None)
        } else if is_text(loader) {
            let map = purpose.has_sourcemap().then(|| format!("{}.map", file.display()));
            let map = map.and_then(|map| fs::read_to_string(map).ok());
            let map = map.map(|json| parse_map(&json)).transpose()?;
            Content::Text(fs::read_to_string(&file)?, map)
        } else {
            Content::File(file)
        };
        let module = CompiledModule { loader, content, is_typescript, imports };
        compiled.modules.insert(path, Arc::new(module));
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

/// Compares patterns with the declared files, so tree-shaking never causes a failure.
fn check_plugins_match(library: &Library, plugins: &[AttachedPlugin]) -> Result<()> {
    for AttachedPlugin { used, plugin, .. } in plugins {
        let patterns = plugin.files();
        let may_match_nothing = used.may_match_nothing || patterns.is_empty();
        ensure!(
            may_match_nothing
                || library
                    .srcs
                    .keys()
                    .any(|path| matches_any(&patterns, cell_relative_path(&library.id, path))),
            "plugin `{}` matches none of this library's files (patterns {patterns:?})",
            used.name
        );
    }
    Ok(())
}

pub fn matches_any(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|pattern| glob_match(pattern, path))
}

fn matching_plugins<'a>(
    plugins: &'a [AttachedPlugin<'a>],
    library_id: &str,
    path: &str,
) -> Vec<&'a AttachedPlugin<'a>> {
    let match_path = cell_relative_path(library_id, path);
    plugins.iter().filter(|attached| matches_any(&attached.plugin.files(), match_path)).collect()
}

fn compile_file(
    library: &Library,
    mode: Mode,
    purpose: Purpose,
    plugins: &[AttachedPlugin],
    path: &str,
    file: &Path,
    compiled: &mut Compiled,
) -> Result<CompiledModule> {
    let matching = matching_plugins(plugins, &library.id, path);
    for AttachedPlugin { context, plugin, .. } in &matching {
        if let Some(code) = plugin.load(context, path)? {
            let module = Module { path: path.into(), code };
            return compile_text(library, mode, purpose, &matching, module, Loader::Code, compiled);
        }
    }
    let loader = library.loader(path);
    if !is_text(loader) {
        let content = Content::File(file.to_path_buf());
        return Ok(CompiledModule::new(loader, content));
    }
    let code = fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let module = Module { path: path.into(), code };
    compile_text(library, mode, purpose, &matching, module, loader, compiled)
}

fn compile_text(
    library: &Library,
    mode: Mode,
    purpose: Purpose,
    plugins: &[&AttachedPlugin],
    mut module: Module,
    loader: Loader,
    compiled: &mut Compiled,
) -> Result<CompiledModule> {
    for AttachedPlugin { used, context, plugin } in plugins {
        let transformed = plugin.transform(context, &mut module);
        transformed.with_context(|| format!("plugin `{}`", used.name))?;
        if let Some(value) = plugin.collect(&module)? {
            let collected = compiled.collected.entry(used.name.clone()).or_default();
            collected.0.push((module.path.clone(), value));
        }
    }
    if loader != Loader::Code {
        return Ok(CompiledModule::new(loader, Content::Text(module.code, None)));
    }
    let sourcemap = match purpose {
        Purpose::Link { .. } if has_plain_typescript(library, &module.path) => {
            let content = Content::Text(module.code, None);
            return Ok(CompiledModule {
                is_typescript: true,
                ..CompiledModule::new(loader, content)
            });
        }
        Purpose::Link { sourcemap } => sourcemap,
        Purpose::Check => false,
    };
    compile_code_inner(&library.tsconfig, &library.define, mode, module, sourcemap, purpose.emit_code())
}

/// Compiles virtual modules claimed by plugins, including ones imported by other virtual modules.
fn compile_virtual_modules(
    library: &Library,
    mode: Mode,
    purpose: Purpose,
    plugins: &[AttachedPlugin],
    compiled: &mut Compiled,
) -> Result<()> {
    if plugins.is_empty() {
        return Ok(());
    }
    let mut pending: Vec<String> = compiled.modules.keys().cloned().collect();
    let mut owners: BTreeMap<String, &str> = BTreeMap::new();
    while let Some(path) = pending.pop() {
        let module = &compiled.modules[&path];
        if module.loader != Loader::Code {
            continue;
        }
        for specifier in module.imports(&path)?.runtime {
            let Some((name, attached)) = claim(plugins, &specifier)? else {
                continue;
            };
            let plugin_name = attached.used.name.as_str();
            let owner = *owners.entry(name.clone()).or_insert(plugin_name);
            ensure!(
                owner == plugin_name,
                "plugins `{owner}` and `{plugin_name}` both provide `{name}`"
            );
            ensure!(
                !library.srcs.contains_key(&name),
                "a plugin resolved `{specifier}` to the source file {name}"
            );
            if !compiled.modules.contains_key(&name) {
                let code = attached
                    .plugin
                    .load(&attached.context, &name)?
                    .with_context(|| format!("plugin `{plugin_name}` did not load `{name}`"))?;
                // Keep the providing plugin so `files() = []` providers still transform and collect
                // their own virtual modules; filter other plugins by `files()` and preserve order.
                let matching: Vec<_> = plugins
                    .iter()
                    .filter(|candidate| {
                        candidate.used.name == plugin_name
                            || matches_any(&candidate.plugin.files(), &name)
                    })
                    .collect();
                let module = Module { path: name.clone(), code };
                let module = compile_text(
                    library,
                    mode,
                    purpose,
                    &matching,
                    module,
                    Loader::Code,
                    compiled,
                )?;
                compiled.modules.insert(name.clone(), Arc::new(module));
                pending.push(name.clone());
            }
            compiled.virtual_imports.insert(specifier, name);
        }
    }
    Ok(())
}

/// The virtual module behind `specifier` and the plugin that provides it. Plugins are only asked
/// about the names they declare.
fn claim<'a>(
    plugins: &'a [AttachedPlugin<'a>],
    specifier: &str,
) -> Result<Option<(String, &'a AttachedPlugin<'a>)>> {
    for attached in plugins.iter().filter(|attached| attached.used.claims(specifier)) {
        if let Some(name) = attached.plugin.resolve(specifier)? {
            return Ok(Some((name, attached)));
        }
    }
    Ok(None)
}

/// Whether `path` can go to Rolldown as it is, which then inlines `enum`s across modules.
///
/// Compiling a file like this leaves nothing that depends on the library or the mode. JSX does.
pub fn is_plain_typescript(path: &str) -> bool {
    matches!(extension(path), "ts" | "mts")
}

/// Whether Rolldown would compile the library's file `path` in the same way as [`compile_code`].
fn has_plain_typescript(library: &Library, path: &str) -> bool {
    is_plain_typescript(path)
        && library.plugins.is_empty()
        && library.define.is_empty()
        && library.tsconfig == EmitOptions::default()
}

/// Strips types and applies `tsconfig` and `define`. Without those, plain JavaScript is unchanged.
pub fn compile_code(
    tsconfig: &EmitOptions,
    define: &BTreeMap<String, String>,
    mode: Mode,
    module: Module,
    sourcemap: bool,
) -> Result<CompiledModule> {
    compile_code_inner(tsconfig, define, mode, module, sourcemap, true)
}

pub(crate) fn compile_code_for_check(
    tsconfig: &EmitOptions,
    define: &BTreeMap<String, String>,
    mode: Mode,
    module: Module,
) -> Result<CompiledModule> {
    compile_code_inner(tsconfig, define, mode, module, false, false)
}

fn compile_code_inner(
    tsconfig: &EmitOptions,
    define: &BTreeMap<String, String>,
    mode: Mode,
    module: Module,
    sourcemap: bool,
    emit_code: bool,
) -> Result<CompiledModule> {
    let loader = Loader::Code;
    let plain = matches!(extension(&module.path), "js" | "mjs" | "cjs");
    if plain && define.is_empty() && *tsconfig == EmitOptions::default() {
        return Ok(CompiledModule::new(loader, Content::Text(module.code, None)));
    }
    let allocator = Allocator::default();
    let path = Path::new(&module.path);
    let mut program = parse(&allocator, &module.path, &module.code)?;
    let declared = ImportCollector::collect(&program).specifiers;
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
    let ImportCollector { specifiers: runtime, urls, .. } = ImportCollector::collect(&program);
    let content = if emit_code {
        let options = CodegenOptions {
            source_map_path: sourcemap.then(|| path.to_path_buf()),
            ..Default::default()
        };
        let output = Codegen::new().with_options(options).build(&program);
        Content::Text(output.code, output.map.map(|map| Box::new(map.into_owned())))
    } else {
        Content::Text(String::new(), None)
    };
    Ok(CompiledModule {
        loader,
        content,
        is_typescript: false,
        imports: Some(Imports { declared, runtime, urls }),
    })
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

/// Finds the imports and ambient modules of `code`.
pub fn parse_imports(path: &str, code: &str) -> Result<ImportCollector> {
    let allocator = Allocator::default();
    Ok(ImportCollector::collect(&parse(&allocator, path, code)?))
}

#[derive(Default)]
pub struct ImportCollector {
    pub specifiers: BTreeSet<String>,
    /// Names, possibly with a `*`, in `declare module "…"`.
    pub ambient_modules: BTreeSet<String>,
    /// Files in `new URL("…", import.meta.url)`.
    pub urls: BTreeSet<String>,
}

impl ImportCollector {
    fn collect(program: &Program) -> ImportCollector {
        let mut collector = ImportCollector::default();
        collector.visit_program(program);
        collector
    }
}

impl<'a> Visit<'a> for ImportCollector {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.specifiers.insert(import.source.value.to_string());
    }

    fn visit_export_from_declaration(&mut self, export: &ExportFromDeclaration<'a>) {
        self.specifiers.insert(export.source.value.to_string());
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        self.specifiers.insert(export.source.value.to_string());
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        if let Expression::StringLiteral(source) = &import.source {
            self.specifiers.insert(source.value.to_string());
        }
        walk::walk_import_expression(self, import);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(source) = call.common_js_require() {
            self.specifiers.insert(source.value.to_string());
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        if new.callee.is_specific_id("URL")
            && let [Argument::StringLiteral(url), base] = new.arguments.as_slice()
            && base.as_expression().is_some_and(is_import_meta_url)
        {
            self.urls.insert(url.value.to_string());
        }
        walk::walk_new_expression(self, new);
    }

    fn visit_ts_import_type(&mut self, import: &TSImportType<'a>) {
        self.specifiers.insert(import.source.value.to_string());
        walk::walk_ts_import_type(self, import);
    }

    fn visit_ts_external_module_declaration(&mut self, module: &TSExternalModuleDeclaration<'a>) {
        self.ambient_modules.insert(module.id.value.to_string());
        walk::walk_ts_external_module_declaration(self, module);
    }
}

fn is_import_meta_url(expression: &Expression) -> bool {
    let Expression::StaticMemberExpression(member) = expression else {
        return false;
    };
    member.property.name == "url" && matches!(member.object, Expression::ImportMeta(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn write_and_read_compiled_use_opaque_paths_and_preserve_metadata() {
        // Arrange: compiled modules with a NUL traversal id, colliding ts/tsx stems, and index.json.
        let temp = tempdir().unwrap();
        let out = temp.path().join("compiled");
        let map =
            parse_map(r#"{"version":3,"sources":["a.ts"],"names":[],"mappings":""}"#).unwrap();
        let mut compiled = Compiled::default();
        compiled.modules.insert(
            "\0virtual:../../escape".into(),
            Arc::new(CompiledModule::new(
                Loader::Code,
                Content::Text("export const v = 1;".into(), None),
            )),
        );
        compiled.modules.insert(
            "a.ts".into(),
            Arc::new(CompiledModule {
                is_typescript: true,
                ..CompiledModule::new(
                    Loader::Code,
                    Content::Text("export const a: number = 1;".into(), Some(map)),
                )
            }),
        );
        compiled.modules.insert(
            "a.tsx".into(),
            Arc::new(CompiledModule::new(
                Loader::Code,
                Content::Text("export const b = 2;".into(), None),
            )),
        );
        compiled.modules.insert(
            "index.json".into(),
            Arc::new(CompiledModule::new(
                Loader::Json,
                Content::Text(r#"{"ok":true}"#.into(), None),
            )),
        );

        // Act: write the prebundle directory and read it back with source maps enabled.
        write_compiled(&compiled, &out).unwrap();
        let loaded = read_compiled(&out, Purpose::Link { sourcemap: true }).unwrap();

        // Assert: only opaque indexed files and index.json exist, and metadata round-trips.
        assert!(!temp.path().join("escape").exists());
        assert!(out.join("index.json").is_file());
        assert!(out.join("modules/0").is_file());
        assert!(out.join("modules/1").is_file());
        assert!(out.join("modules/1.map").is_file());
        assert!(out.join("modules/2").is_file());
        assert!(out.join("modules/3").is_file());
        assert_eq!(loaded.modules.len(), 4);
        assert!(!loaded.modules["\0virtual:../../escape"].is_typescript);
        assert!(loaded.modules["a.ts"].is_typescript);
        assert!(!loaded.modules["a.tsx"].is_typescript);
        assert_eq!(loaded.modules["index.json"].loader, Loader::Json);
        assert!(matches!(&loaded.modules["a.ts"].content, Content::Text(_, Some(_))));
        assert!(matches!(
            &loaded.modules["index.json"].content,
            Content::Text(code, None) if code == r#"{"ok":true}"#
        ));
    }
}
