//! Links libraries into a bundle with Rolldown.
//!
//! A module's id is its logical path, and its code always comes from [`compile`], so Rolldown sees
//! the same graph for raw and precompiled libraries.
//!
//! [`compile`]: crate::compile

use crate::compile::{Compiled, CompiledModule, Content, compile_code, load_or_compile};
use crate::css::{self, CssHost};
use crate::manifest::{
    Bundle, Entry, Format, Library, Loader, Mode, Platform, matches_virtual, write_file,
};
use crate::npm::{NpmModule, NpmResolver, NpmTarget};
use crate::plugin::{Collected, Module, Registry};
use crate::plugins::{VIRTUAL, bundle_plugins};
use crate::resolve::{Graph, Node, Target};
use crate::tsconfig::{EmitOptions, Jsx};
use anyhow::{Context, Result, anyhow, bail, ensure};
use arcstr::ArcStr;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use nodejs_built_in_modules::is_nodejs_builtin_module;
use rayon::prelude::*;
use rolldown::{
    AddonOutputOption, Bundler, BundlerOptions, BundlerTransformOptions, CodeSplittingMode, Either,
    InputItem, OutputFormat, RawMinifyOptions, ResolveOptions, SourceMapType,
};
use rolldown_common::side_effects::HookSideEffects;
use rolldown_common::{
    EmittedAsset, ImportKind, ModuleType, Output, OutputAsset, RUNTIME_MODULE_KEY,
    ResolvedExternal, StrOrBytes,
};
use rolldown_error::{BuildDiagnostic, DiagnosticOptions, EventKind};
use rolldown_plugin::{
    HookGenerateBundleArgs, HookLoadArgs, HookLoadOutput, HookLoadReturn, HookNoopReturn,
    HookResolveIdArgs, HookResolveIdOutput, HookResolveIdReturn, HookUsage, Plugin, PluginContext,
    PluginHookMeta, PluginOrder, Pluginable, SharedLoadPluginContext,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::runtime::Runtime;

const IGNORED: &str = "\0ignored";
/// Among plugins with the same order the host is first, as it is listed first.
const BEFORE_BUNDLE_PLUGINS: PluginHookMeta = PluginHookMeta { order: Some(PluginOrder::Pre) };

/// Links `bundle` and returns its output files. Paths in the manifest are relative to `root`.
pub fn link(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Vec<Output>> {
    let host = Arc::new(Host::new(root, bundle, registry)?);
    let input = host.entries(bundle)?;
    let collected = collect(&host);
    let mut plugins: Vec<Arc<dyn Pluginable>> = vec![Arc::clone(&host) as Arc<dyn Pluginable>];
    plugins.extend(bundle_plugins(registry, bundle, collected, &host)?);
    plugins.push(Arc::new(DenyFallback { host: Arc::clone(&host) }));
    let describe =
        |errors: &[BuildDiagnostic]| anyhow!("{}: {}", bundle.label, render(errors, root));
    let options = BundlerOptions {
        post_banner: Some(chunk_text(&host, |added| added.banner)),
        post_footer: Some(chunk_text(&host, |added| added.footer)),
        ..options(root, bundle, input)
    };
    let output = Runtime::new()?.block_on(async {
        Bundler::with_plugins(options, plugins)
            .map_err(|errors| describe(&errors))?
            .generate()
            .await
            .map_err(|errors| describe(&errors))
    })?;
    let unresolved = output.warnings.into_iter();
    let unresolved: Vec<_> = unresolved
        .filter(|warning| matches!(warning.kind(), EventKind::UnresolvedImport))
        .collect();
    ensure!(unresolved.is_empty(), describe(&unresolved));
    host.check_peers().with_context(|| bundle.label.clone())?;
    let mut names = HashSet::new();
    for output in &output.assets {
        let name = output.filename();
        ensure!(names.insert(name), "{}: two outputs are called {name}", bundle.label);
    }
    Ok(output.assets)
}

/// Writes linked files and the bundle's static files to `out`.
pub fn write(root: &Path, bundle: &Bundle, outputs: &[Output], out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    for (path, content) in files(root, bundle, outputs)? {
        write_file(&out.join(path), content)?;
    }
    Ok(())
}

/// Output path to content, for linked files and the bundle's static files.
pub(crate) fn files(
    root: &Path,
    bundle: &Bundle,
    outputs: &[Output],
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files: BTreeMap<_, _> = outputs
        .iter()
        .map(|output| (output.filename().to_string(), output.content_as_bytes().to_vec()))
        .collect();
    for (path, file) in static_files(root, bundle)? {
        let content = fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        ensure!(
            files.insert(path.clone(), content).is_none(),
            "{}: static file {path} replaces an output",
            bundle.label
        );
    }
    Ok(files)
}

/// Output path to file on disk, with each static directory replaced by the files inside it.
pub(crate) fn static_files(root: &Path, bundle: &Bundle) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    let mut pending: Vec<_> = bundle
        .static_files
        .iter()
        .map(|(path, file)| (path.trim_start_matches("./").to_string(), root.join(file)))
        .collect();
    while let Some((path, file)) = pending.pop() {
        if !file.is_dir() {
            found.push((path, file));
            continue;
        }
        // `.` puts the directory's files at the top of the output.
        let prefix = if path == "." { String::new() } else { format!("{path}/") };
        for entry in fs::read_dir(&file).with_context(|| format!("reading {}", file.display()))? {
            let entry = entry?;
            pending
                .push((format!("{prefix}{}", entry.file_name().to_string_lossy()), entry.path()));
        }
    }
    found.sort();
    Ok(found)
}

fn options(root: &Path, bundle: &Bundle, input: Vec<InputItem>) -> BundlerOptions {
    let (format, extension) = match bundle.format {
        Format::Esm => (OutputFormat::Esm, "mjs"),
        Format::Cjs => (OutputFormat::Cjs, "cjs"),
        Format::Iife => (OutputFormat::Iife, "js"),
    };
    let node_env = format!("\"{}\"", bundle.mode.node_env());
    let define = [("process.env.NODE_ENV".to_string(), node_env)];
    let code_splitting = !bundle.single_file && bundle.format != Format::Iife;
    BundlerOptions {
        input: Some(input),
        cwd: Some(root.to_path_buf()),
        platform: Some(match bundle.platform {
            Platform::Browser => rolldown::Platform::Browser,
            Platform::Node => rolldown::Platform::Node,
            Platform::Neutral => rolldown::Platform::Neutral,
        }),
        format: Some(format),
        entry_filenames: Some(format!("[name].{extension}").into()),
        chunk_filenames: Some(format!("chunk-[hash].{extension}").into()),
        code_splitting: Some(CodeSplittingMode::Bool(code_splitting)),
        strict_execution_order: Some(bundle.strict_execution_order),
        define: Some(define.into_iter().chain(bundle.define.clone()).collect()),
        minify: Some(RawMinifyOptions::Bool(bundle.minify)),
        sourcemap: bundle.sourcemap.then_some(SourceMapType::File),
        tsconfig: Some(rolldown::TsConfig::Auto(false)),
        transform: Some(BundlerTransformOptions {
            // Compiling already lowered all JSX except what a library asked to preserve.
            jsx: Some(Either::Left("preserve".into())),
            target: (!bundle.target.is_empty()).then(|| Either::Left(bundle.target.clone())),
            ..Default::default()
        }),
        // Imports the host does not know must not fall back to a stray `node_modules`.
        resolve: Some(ResolveOptions { modules: Some(vec![]), ..Default::default() }),
        ..Default::default()
    }
}

fn render(errors: &[BuildDiagnostic], root: &Path) -> String {
    let options = DiagnosticOptions { cwd: root.to_path_buf() };
    let errors = errors.iter();
    let messages: Vec<_> =
        errors.map(|error| error.to_diagnostic_with(&options).to_string()).collect();
    messages.join("\n")
}

/// Merges what each library's plugins collected, in dependency order.
fn collect(host: &Host) -> BTreeMap<String, Collected> {
    let mut merged: BTreeMap<String, Collected> = BTreeMap::new();
    for (plugin, collected) in host.compiled.iter().flat_map(|library| &library.collected) {
        let target = merged.entry(plugin.clone()).or_default();
        target.0.extend(collected.0.iter().cloned());
    }
    merged
}

/// What a module id belongs to.
enum Owner<'a> {
    /// A library and the module's key in [`Compiled::modules`].
    Library(usize, &'a str),
    /// An npm package. Its module ids are paths on disk.
    Package(usize),
}

/// The Rolldown plugin that resolves and loads every module of the graph.
#[derive(Debug)]
pub(crate) struct Host {
    root: PathBuf,
    graph: Graph,
    /// Same order as `graph.libraries`.
    compiled: Vec<Compiled>,
    /// npm package directory to its position in `graph.packages`.
    packages: HashMap<PathBuf, usize>,
    npm: NpmResolver,
    platform: Platform,
    mode: Mode,
    minify: bool,
    allow_node_builtins: bool,
    /// npm packages with at least one loaded module.
    loaded_packages: Mutex<BTreeSet<usize>>,
    /// Id of each module that a bundle plugin provides to the name of that plugin.
    virtual_modules: Mutex<HashMap<String, String>>,
    /// Chunk name to what bundle plugins add to it.
    added: Mutex<HashMap<ArcStr, Added>>,
}

/// Text around a chunk. Rolldown minifies the banners and footers of plugins, which removes
/// comments, so the host collects them and passes them on as text to add afterwards.
#[derive(Clone, Debug, Default)]
pub(crate) struct Added {
    pub banner: Option<String>,
    pub footer: Option<String>,
}

fn chunk_text(host: &Arc<Host>, select: fn(Added) -> Option<String>) -> AddonOutputOption {
    let host = Arc::clone(host);
    AddonOutputOption::Fn(Arc::new(move |chunk| {
        let added = host.added.lock().unwrap_or_else(PoisonError::into_inner);
        let text = added.get(&chunk.filename).cloned().and_then(select);
        Box::pin(async { Ok(text) })
    }))
}

impl Host {
    fn new(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Host> {
        let graph =
            Graph::new(bundle.libraries.clone(), bundle.packages.clone(), &bundle.associates)?;
        for library in &graph.libraries {
            ensure!(
                library.platforms.contains(&bundle.platform)
                    || library.platforms.contains(&Platform::Neutral),
                "{} does not support platform {:?}, required by {}",
                library.id,
                bundle.platform,
                bundle.label
            );
        }
        let compile = |library| load_or_compile(root, library, bundle.mode, registry);
        let compiled = graph.libraries.par_iter().map(compile).collect::<Result<_>>()?;
        let packages = graph.packages.iter().enumerate();
        let packages =
            packages.map(|(index, package)| (root.join(&package.directory), index)).collect();
        let npm = NpmResolver::new(
            root,
            &graph.packages,
            bundle.platform,
            bundle.mode,
            bundle.allow_node_builtins,
        );
        Ok(Host {
            root: root.to_path_buf(),
            graph,
            compiled,
            packages,
            npm,
            platform: bundle.platform,
            mode: bundle.mode,
            minify: bundle.minify,
            allow_node_builtins: bundle.allow_node_builtins,
            loaded_packages: Mutex::default(),
            virtual_modules: Mutex::default(),
            added: Mutex::default(),
        })
    }

    fn entries(&self, bundle: &Bundle) -> Result<Vec<InputItem>> {
        let entry = |(name, entry): (&String, &Entry)| {
            let node = self.graph.node(&entry.library);
            let node = node.with_context(|| format!("unknown entry {}", entry.library))?;
            let target = match (node, &entry.path) {
                (Node::Library(library), Some(path)) => {
                    Target::File { library, path: path.clone() }
                }
                _ => self.graph.resolve_export(node, ".".into(), &entry.library)?,
            };
            let import = self.locate(target, false)?.context("entry not found")?.id;
            Ok(InputItem { name: Some(name.clone()), import: import.to_string() })
        };
        bundle.entries.iter().map(entry).collect()
    }

    fn id(&self, path: &str) -> String {
        self.root.join(path).to_string_lossy().into_owned()
    }

    fn owner<'a>(&self, id: &'a str) -> Option<Owner<'a>> {
        if let Some(rest) = id.strip_prefix(VIRTUAL) {
            let (library, name) = rest.split_once('|')?;
            return match self.graph.node(library)? {
                Node::Library(library) => Some(Owner::Library(library, name)),
                Node::Package(_) => None,
            };
        }
        let path = Path::new(id);
        if let Some(package) = path.ancestors().find_map(|parent| self.packages.get(parent)) {
            return Some(Owner::Package(*package));
        }
        let path = path.strip_prefix(&self.root).ok()?.to_str()?;
        Some(Owner::Library(self.graph.owner(path)?, path))
    }

    /// Whether bundle plugins may answer the import of `specifier` by the module `importer`: only if
    /// its library expects that, or if a bundle plugin provides the module itself.
    pub(crate) fn allows_bundle_import(&self, importer: &str, specifier: &str) -> bool {
        match self.owner(importer) {
            Some(Owner::Library(library, _)) => {
                matches_virtual(&self.graph.libraries[library].bundle_imports, specifier)
            }
            Some(Owner::Package(_)) => false,
            None => self.virtual_module_owner(importer).is_some(),
        }
    }

    /// Records that `plugin` provides the module `id`, which nothing else may provide.
    pub(crate) fn add_virtual_module(&self, id: &str, plugin: &str) -> Result<()> {
        ensure!(
            self.owner(id).is_none() && id != IGNORED,
            "plugin `{plugin}` resolved an import to {id}, which it does not own"
        );
        let mut modules = self.virtual_modules.lock().unwrap_or_else(PoisonError::into_inner);
        let owner = modules.entry(id.into()).or_insert_with(|| plugin.into());
        ensure!(owner == plugin, "plugins `{owner}` and `{plugin}` both provide `{id}`");
        Ok(())
    }

    /// Adds `text` to what plugins that ran before put in the same place of a chunk.
    pub(crate) fn add_to_chunk(
        &self,
        chunk: &ArcStr,
        text: Option<String>,
        place: fn(&mut Added) -> &mut Option<String>,
    ) {
        let Some(text) = text else {
            return;
        };
        let mut added = self.added.lock().unwrap_or_else(PoisonError::into_inner);
        let place = place(added.entry(chunk.clone()).or_default());
        *place =
            Some(place.take().map_or_else(|| text.clone(), |before| format!("{before}\n{text}")));
    }

    /// Name of the bundle plugin that provides the module `id`.
    pub(crate) fn virtual_module_owner(&self, id: &str) -> Option<String> {
        let modules = self.virtual_modules.lock().unwrap_or_else(PoisonError::into_inner);
        modules.get(id).cloned()
    }

    fn resolve(
        &self,
        id: &str,
        specifier: &str,
        kind: ImportKind,
    ) -> Result<Option<HookResolveIdOutput>> {
        let is_require = kind == ImportKind::Require;
        match self.owner(id) {
            None => Ok(None),
            Some(Owner::Library(importer, path)) => {
                self.resolve_library_import(importer, path, specifier, is_require)
            }
            Some(Owner::Package(importer)) => {
                self.resolve_package_import(importer, id, specifier, is_require)
            }
        }
    }

    fn resolve_library_import(
        &self,
        importer: usize,
        path: &str,
        specifier: &str,
        is_require: bool,
    ) -> Result<Option<HookResolveIdOutput>> {
        let library = &self.graph.libraries[importer];
        if let Some(name) = self.compiled[importer].virtual_imports.get(specifier) {
            let id = format!("{VIRTUAL}{}|{name}", library.id);
            return Ok(Some(HookResolveIdOutput::from_id(id)));
        }
        if is_nodejs_builtin_module(specifier) {
            ensure!(
                self.platform == Platform::Node || self.allow_node_builtins,
                "{}: {path} imports `{specifier}`, which only exists in Node",
                library.id
            );
            return Ok(Some(external(specifier)));
        }
        if is_runtime_helper(specifier) || matches_virtual(&library.bundle_imports, specifier) {
            return Ok(None);
        }
        let target = self
            .graph
            .resolve(importer, path, specifier)
            .with_context(|| format!("{}: {path}", library.id))?;
        let target = target.with_context(|| unresolved(library, path, specifier))?;
        let resolved = self.locate(target, is_require)?;
        resolved.with_context(|| unresolved(library, path, specifier)).map(Some)
    }

    /// Tries the package's own files before its deps. `None` leaves the import unresolved, which
    /// Rolldown allows inside `try { require() }`.
    fn resolve_package_import(
        &self,
        importer: usize,
        id: &str,
        specifier: &str,
        is_require: bool,
    ) -> Result<Option<HookResolveIdOutput>> {
        if (self.platform == Platform::Node || self.allow_node_builtins)
            && is_nodejs_builtin_module(specifier)
        {
            return Ok(Some(external(specifier)));
        }
        let directory = Path::new(id).parent().context("module without a directory")?;
        if let Some(target) = self.npm.resolve_from(importer, directory, specifier, is_require)? {
            return Ok(Some(npm_output(target)));
        }
        match self.graph.resolve_name(Node::Package(importer), specifier)? {
            Some(target) => self.locate(target, is_require),
            None => Ok(None),
        }
    }

    /// Picks the file behind `target`.
    fn locate(&self, target: Target, is_require: bool) -> Result<Option<HookResolveIdOutput>> {
        match target {
            Target::File { library, path } => {
                let library = &self.graph.libraries[library];
                let has_side_effects = match &library.side_effects {
                    _ if library.loader(&path) == Loader::Css => Some(true),
                    Some(files) => Some(files.contains(&path)),
                    None => None,
                };
                Ok(Some(HookResolveIdOutput {
                    side_effects: has_side_effects.map(side_effects),
                    ..HookResolveIdOutput::from_id(self.id(&path))
                }))
            }
            Target::Package { package, subpath } => {
                let target = self.npm.resolve_package(package, &subpath, is_require)?;
                Ok(target.map(npm_output))
            }
        }
    }

    /// Reads a module as compiled code, compiling npm TypeScript on the way.
    fn module(&self, id: &str) -> Result<Option<Cow<'_, CompiledModule>>> {
        match self.owner(id) {
            None => Ok(None),
            Some(Owner::Library(library, path)) => {
                let module = self.compiled[library].modules.get(path);
                Ok(Some(Cow::Borrowed(module.with_context(|| format!("no module {id}"))?)))
            }
            Some(Owner::Package(package)) => {
                self.loaded_packages.lock().unwrap_or_else(PoisonError::into_inner).insert(package);
                Ok(Some(Cow::Owned(read_package_module(id, self.mode)?)))
            }
        }
    }

    /// Only libraries that preserve JSX still have some after compiling.
    fn code_type(&self, id: &str) -> ModuleType {
        match self.owner(id) {
            Some(Owner::Library(library, _))
                if self.graph.libraries[library].tsconfig.jsx == Jsx::Preserve =>
            {
                ModuleType::Jsx
            }
            _ => ModuleType::Js,
        }
    }

    /// Fails if a package that others expect to share, such as `react`, was loaded twice.
    fn check_peers(&self) -> Result<()> {
        let loaded = self.loaded_packages.lock().unwrap_or_else(PoisonError::into_inner);
        let packages: Vec<_> = loaded.iter().map(|index| &self.graph.packages[*index]).collect();
        for (package, index) in packages.iter().zip(loaded.iter()) {
            for peer in self.npm.peers(*index)? {
                let copies = packages.iter().filter(|package| package.name == *peer);
                let copies: Vec<_> = copies.map(|package| package.id.as_str()).collect();
                ensure!(
                    copies.len() < 2,
                    "{} needs a single `{peer}`, but the bundle loads {}",
                    package.id,
                    copies.join(" and ")
                );
            }
        }
        Ok(())
    }

    fn text(&self, id: &str) -> Result<String> {
        match self.module(id)?.map(Cow::into_owned) {
            Some(CompiledModule { content: Content::Text(code, _), .. }) => Ok(code),
            _ => bail!("{id} is not a text file"),
        }
    }

    fn emit_file(&self, ctx: &PluginContext, file: &Path, name: &Path) -> Result<ArcStr> {
        let source = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        let name = name.file_name().map(|name| name.to_string_lossy().into_owned());
        let asset = EmittedAsset { name, source: StrOrBytes::Bytes(source), ..Default::default() };
        ctx.emit_file(asset, None, None)
    }

    /// Concatenates an entry's stylesheets in the order their modules execute.
    fn stylesheet(&self, ctx: &PluginContext, entry: &str) -> Result<String> {
        let mut code = String::new();
        for id in execution_order(ctx, entry) {
            let is_css = self.module(&id)?.is_some_and(|module| module.loader == Loader::Css);
            if !is_css {
                continue;
            }
            let sheet = css::bundle(self, &self.root, Path::new(&id), self.minify)
                .with_context(|| id.clone())?;
            let mut sheet_code = sheet.code;
            for (placeholder, url, importer) in sheet.urls {
                let (path, suffix) = split_url_suffix(&url);
                let file = CssHost::resolve(self, &importer, path)?;
                let module = self.module(&file.to_string_lossy())?.map(Cow::into_owned);
                let source = match module.map(|module| module.content) {
                    Some(Content::File(source)) => source,
                    _ => bail!("`url({url})` must point to a binary asset"),
                };
                let reference = self.emit_file(ctx, &source, &file)?;
                let name = ctx.get_file_name(&reference)?;
                sheet_code = sheet_code.replace(&placeholder, &format!("{name}{suffix}"));
            }
            code.push_str(&sheet_code);
            code.push('\n');
        }
        Ok(code)
    }
}

fn read_package_module(path: &str, mode: Mode) -> Result<CompiledModule> {
    let loader = Loader::for_path(path);
    if loader == Loader::Url {
        let content = Content::File(PathBuf::from(path));
        return Ok(CompiledModule { loader, content, imports: None });
    }
    let code = fs::read(path).with_context(|| format!("reading {path}"))?;
    let code = String::from_utf8_lossy(&code).into_owned();
    if loader != Loader::Code {
        return Ok(CompiledModule { loader, content: Content::Text(code, None), imports: None });
    }
    let module = Module { path: path.to_string(), code };
    compile_code(&EmitOptions::default(), &BTreeMap::new(), mode, module)
}

fn unresolved(library: &Library, path: &str, specifier: &str) -> String {
    format!("{}: {path} imports `{specifier}`, which none of its `deps` provide", library.id)
}

/// Helpers for lowered syntax, provided by Rolldown itself.
pub fn is_runtime_helper(specifier: &str) -> bool {
    specifier.starts_with("@oxc-project/runtime/")
}

fn side_effects(has_side_effects: bool) -> HookSideEffects {
    if has_side_effects { HookSideEffects::True } else { HookSideEffects::False }
}

fn external(specifier: &str) -> HookResolveIdOutput {
    HookResolveIdOutput {
        external: Some(ResolvedExternal::Bool(true)),
        side_effects: Some(HookSideEffects::False),
        ..HookResolveIdOutput::from_id(specifier)
    }
}

fn npm_output(target: NpmTarget) -> HookResolveIdOutput {
    let NpmTarget::Module(NpmModule { path, package_json, side_effects: declared }) = target else {
        return match target {
            NpmTarget::Ignored => HookResolveIdOutput::from_id(IGNORED),
            NpmTarget::Builtin(name) => external(&name),
            NpmTarget::Module(_) => unreachable!(),
        };
    };
    let path = path.to_string_lossy();
    let declared = if path.ends_with(".css") { Some(true) } else { declared };
    HookResolveIdOutput {
        side_effects: declared.map(side_effects),
        package_json_path: package_json.map(|path| path.to_string_lossy().into_owned()),
        ..HookResolveIdOutput::from_id(path.as_ref())
    }
}

/// Post-order walk of the import graph: dependencies first, dynamic imports after static ones.
fn execution_order(ctx: &PluginContext, entry: &str) -> Vec<String> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(entry.to_string(), false)];
    while let Some((id, visited)) = stack.pop() {
        if visited {
            order.push(id);
            continue;
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        stack.push((id.clone(), true));
        if let Some(info) = ctx.get_module_info(&id) {
            let imports = info.imported_ids.iter().chain(&info.dynamically_imported_ids);
            let imports: Vec<_> = imports.map(|id| (id.to_string(), false)).collect();
            stack.extend(imports.into_iter().rev());
        }
    }
    order
}

/// Splits `font.woff#iefix` into the file and the part browsers interpret.
fn split_url_suffix(url: &str) -> (&str, &str) {
    url.split_at(url.find(['?', '#']).unwrap_or(url.len()))
}

impl CssHost for Host {
    fn read(&self, file: &Path) -> Result<String> {
        self.text(&file.to_string_lossy())
    }

    /// CSS treats `button.css` as relative, so that is tried before package names.
    fn resolve(&self, importer: &Path, specifier: &str) -> Result<PathBuf> {
        let importer = importer.to_string_lossy();
        let relative = format!("./{specifier}");
        let resolved = match Host::resolve(self, &importer, &relative, ImportKind::AtImport) {
            Ok(Some(resolved)) => Some(resolved),
            _ => Host::resolve(self, &importer, specifier, ImportKind::AtImport)?,
        };
        let resolved =
            resolved.with_context(|| format!("{importer}: cannot find `{specifier}`"))?;
        Ok(PathBuf::from(resolved.id.as_str()))
    }
}

impl Plugin for Host {
    fn name(&self) -> Cow<'static, str> {
        "rules-rolldown:host".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::GenerateBundle
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        match args.importer {
            Some(importer) => self.resolve(importer, args.specifier, args.kind),
            // Entries are ids produced by `entries`.
            None => {
                if !args.is_entry {
                    return Ok(None);
                }
                let is_known = self.owner(args.specifier).is_some();
                Ok(is_known.then(|| HookResolveIdOutput::from_id(args.specifier)))
            }
        }
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        Some(BEFORE_BUNDLE_PLUGINS)
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if args.id == IGNORED {
            return Ok(Some(HookLoadOutput {
                code: "module.exports = {};".into(),
                module_type: Some(ModuleType::Js),
                ..Default::default()
            }));
        }
        let Some(module) = self.module(args.id)? else {
            // Rolldown reads modules that no plugin loads from disk.
            let is_file = Path::new(args.id).is_absolute();
            ensure!(
                !is_file || self.virtual_module_owner(args.id).is_some(),
                "{} is not a file of any library or package in the bundle",
                args.id
            );
            return Ok(None);
        };
        let (code, module_type, map) = match (&module.content, module.loader) {
            (Content::Text(code, map), Loader::Code) => {
                (code.clone(), self.code_type(args.id), map.as_deref().cloned())
            }
            (Content::Text(code, _), Loader::Json) => (code.clone(), ModuleType::Json, None),
            (Content::Text(..), Loader::Css) if args.id.ends_with(".module.css") => {
                let sheet = css::bundle(self, &self.root, Path::new(args.id), self.minify)
                    .with_context(|| args.id.to_string())?;
                (css::classes_module(&sheet.classes), ModuleType::Js, None)
            }
            (Content::Text(..), Loader::Css) => (String::new(), ModuleType::Js, None),
            (Content::Text(code, _), _) => (code.clone(), ModuleType::Text, None),
            (Content::File(file), Loader::DataUrl) => {
                (data_url_module(file)?, ModuleType::Js, None)
            }
            (Content::File(file), _) => {
                let reference = self.emit_file(&ctx, file, Path::new(args.id))?;
                let code = format!("export default import.meta.ROLLDOWN_FILE_URL_{reference};\n");
                (code, ModuleType::Js, None)
            }
        };
        Ok(Some(HookLoadOutput {
            code: code.into(),
            map,
            module_type: Some(module_type),
            ..Default::default()
        }))
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        Some(BEFORE_BUNDLE_PLUGINS)
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let mut stylesheets = Vec::new();
        for output in args.bundle.iter() {
            let Output::Chunk(chunk) = output else {
                continue;
            };
            let Some(entry) = chunk.facade_module_id.as_ref().filter(|_| chunk.is_entry) else {
                continue;
            };
            let code = self.stylesheet(ctx, entry)?;
            if !code.is_empty() {
                stylesheets.push(Output::Asset(Arc::new(OutputAsset {
                    names: vec![],
                    original_file_names: vec![],
                    filename: format!("{}.css", chunk.name).into(),
                    source: StrOrBytes::Str(code),
                })));
            }
        }
        // Added directly rather than emitted, so later plugins see them.
        args.bundle.extend(stylesheets);
        Ok(())
    }

    fn generate_bundle_meta(&self) -> Option<PluginHookMeta> {
        Some(BEFORE_BUNDLE_PLUGINS)
    }
}

/// Blocks Rolldown's filesystem fallback when no plugin resolves an unowned or importerless lookup.
#[derive(Debug)]
struct DenyFallback {
    host: Arc<Host>,
}

impl Plugin for DenyFallback {
    fn name(&self) -> Cow<'static, str> {
        "rules-rolldown:deny-fallback".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        if is_runtime_helper(args.specifier) {
            return Ok(None);
        }
        match args.importer {
            None => bail!("cannot resolve `{}`", args.specifier),
            Some(importer)
                if importer == RUNTIME_MODULE_KEY
                    && self.host.virtual_module_owner(importer).is_none()
                    && is_nodejs_builtin_module(args.specifier)
                    && (self.host.platform == Platform::Node || self.host.allow_node_builtins) =>
            {
                Ok(None)
            }
            Some(importer) if matches!(self.host.owner(importer), Some(Owner::Package(_))) => {
                Ok(None)
            }
            Some(importer) => bail!("{importer}: cannot resolve `{}`", args.specifier),
        }
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        Some(PluginHookMeta { order: Some(PluginOrder::Post) })
    }
}

fn data_url_module(file: &Path) -> Result<String> {
    let mime = match crate::manifest::extension(&file.to_string_lossy()) {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    let data = BASE64_STANDARD.encode(fs::read(file)?);
    Ok(format!("export default \"data:{mime};base64,{data}\";\n"))
}
