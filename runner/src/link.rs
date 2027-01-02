//! Links libraries into a bundle with Rolldown.
//!
//! A module's id is its logical path, and its code always comes from [`compile`], so Rolldown sees
//! the same graph for raw and precompiled libraries.
//!
//! [`compile`]: crate::compile

use crate::compile::{
    Compiled, CompiledModule, Content, Purpose, compile_again, compile_code, is_plain_typescript,
    load_or_compile, matches_any,
};
use crate::css::{self, CssHost, Stylesheet};
use crate::manifest::{
    Bundle, Entry, Format, Library, Loader, Mode, Platform, is_declaration, matches_virtual,
    write_file,
};
use crate::npm::{NpmModule, NpmResolver, NpmTarget};
use crate::options::bundler_options;
use crate::output::ChunkGroup;
use crate::plugin::{BundleState, Collected, Module, Registry};
use crate::plugins::{VIRTUAL, bundle_plugins};
use crate::resolve::{Graph, Node, Target, cell_relative_path, is_relative};
use crate::stylesheets::StyleFiles;
use crate::tsconfig::{EmitOptions, Jsx};
use anyhow::{Context, Error, Result, anyhow, bail, ensure};
use arcstr::ArcStr;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
pub(crate) use library_graph::resolve::normalize_path as normalize;
use nodejs_built_in_modules::is_nodejs_builtin_module;
use rayon::prelude::*;
use rolldown::{Bundler, BundlerOptions, InputItem};
use rolldown_common::side_effects::HookSideEffects;
use rolldown_common::{
    EmittedAsset, ImportKind, ModuleType, Output, RUNTIME_MODULE_KEY, ResolvedExternal, StrOrBytes,
    WatcherChangeKind,
};
use rolldown_error::{BuildDiagnostic, DiagnosticOptions, EventKind};
use rolldown_plugin::{
    HookBuildStartArgs, HookGenerateBundleArgs, HookHotUpdateArgs, HookHotUpdateReturn,
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookNoopReturn, HookRenderChunkArgs,
    HookRenderChunkReturn, HookResolveFileUrlArgs, HookResolveFileUrlReturn, HookResolveIdArgs,
    HookResolveIdOutput, HookResolveIdReturn, HookUsage, Plugin, PluginContext, PluginHookMeta,
    PluginOrder, Pluginable, SharedLoadPluginContext,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};
use tokio::runtime::Runtime;

const IGNORED: &str = "\0ignored";
/// Among plugins with the same order the host is first, as it is listed first.
const BEFORE_BUNDLE_PLUGINS: PluginHookMeta = PluginHookMeta { order: Some(PluginOrder::Pre) };

/// The result of linking a bundle.
pub struct Linked {
    pub outputs: Vec<Output>,
    /// Entry name to the stylesheets that a page with it loads, in order.
    pub stylesheets: BTreeMap<String, Vec<String>>,
    /// Whether dynamic imports load stylesheets of their own.
    pub has_dynamic_styles: bool,
}

/// Links `bundle`. Paths in the manifest are relative to `root`.
pub fn link(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Linked> {
    let Prepared { host, options, plugins } = prepare(root, bundle, registry)?;
    let output = Runtime::new()?.block_on(async {
        Bundler::with_plugins(options, plugins)
            .map_err(|errors| host.describe(&errors))?
            .generate()
            .await
            .map_err(|errors| host.describe(&errors))
    })?;
    host.finish(output.assets, output.warnings)
}

/// What Rolldown needs to link a bundle.
pub(crate) struct Prepared {
    pub host: Arc<Host>,
    pub options: BundlerOptions,
    pub plugins: Vec<Arc<dyn Pluginable>>,
}

/// Compiles the libraries of `bundle` and describes the link to Rolldown.
pub(crate) fn prepare(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Prepared> {
    let host = Arc::new(Host::new(root, bundle, registry)?);
    let input = host.entries.iter();
    let input = input.map(|(name, id)| InputItem { name: Some(name.clone()), import: id.clone() });
    let input = input.collect();
    let collected = collect(&host);
    let mut plugins: Vec<Arc<dyn Pluginable>> = vec![Arc::clone(&host) as Arc<dyn Pluginable>];
    plugins.extend(bundle_plugins(registry, bundle, collected, &host)?);
    plugins.push(Arc::new(DenyFallback { host: Arc::clone(&host) }));
    let options = bundler_options(root, bundle, input, &host);
    Ok(Prepared { host, options, plugins })
}

/// Writes linked files and copies the bundle's static files to `out` without buffering them.
pub fn write(root: &Path, bundle: &Bundle, outputs: &[Output], out: &Path) -> Result<()> {
    let statics = static_files(root, bundle)?;
    let mut names: HashSet<&str> = outputs.iter().map(Output::filename).collect();
    for (path, _) in &statics {
        ensure!(
            names.insert(path.as_str()),
            "{}: static file {path} replaces an output",
            bundle.label
        );
    }
    fs::create_dir_all(out)?;
    for output in outputs {
        write_file(&out.join(output.filename()), output.content_as_bytes())?;
    }
    for (path, file) in statics {
        let dest = out.join(&path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&file, &dest)
            .with_context(|| format!("copying {} to {}", file.display(), dest.display()))?;
    }
    Ok(())
}

/// Output path to file on disk, with each static directory replaced by the files inside it.
pub(crate) fn static_files(root: &Path, bundle: &Bundle) -> Result<Vec<(String, PathBuf)>> {
    let mut entries = Vec::with_capacity(bundle.static_files.len() + bundle.static_dirs.len());
    for (path, file) in &bundle.static_files {
        let source = root.join(file);
        validate_output_path(path, source.is_dir())?;
        entries.push((path.clone(), source));
    }
    for dir in &bundle.static_dirs {
        let source = root.join(dir);
        validate_output_path(".", source.is_dir())?;
        entries.push((".".into(), source));
    }
    let found = expand(entries)?;
    for (path, _) in &found {
        validate_output_path(path, false)?;
    }
    Ok(found)
}

pub(crate) fn is_relative_output_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains(['\\', '\0'])
        && path.split('/').all(|segment| !matches!(segment, "" | "." | ".."))
}

fn validate_output_path(path: &str, allow_root_dir: bool) -> Result<()> {
    if allow_root_dir && path == "." {
        return Ok(());
    }
    ensure!(
        is_relative_output_path(path),
        "static file output path `{path}` must be a normalized relative path"
    );
    Ok(())
}

fn normalize_key(path: &Path) -> PathBuf {
    if path.is_absolute() { normalize(path) } else { path.to_path_buf() }
}

/// Replaces each directory in `pending` by the files inside it, with their paths below its own.
pub(crate) fn expand(mut pending: Vec<(String, PathBuf)>) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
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

/// Name and code of the modules that plugins made up.
fn virtual_modules(compiled: &Compiled) -> BTreeMap<String, String> {
    let modules = compiled.virtual_imports.values().map(|name| (name, &compiled.modules[name]));
    modules
        .filter_map(|(name, module)| match &module.content {
            Content::Text(code, _) => Some((name.clone(), code.clone())),
            Content::File(_) => None,
        })
        .collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
    for index in 0..host.compiled.len() {
        for (plugin, collected) in &host.library(index).collected {
            let target = merged.entry(plugin.clone()).or_default();
            target.0.extend(collected.0.iter().cloned());
        }
    }
    merged
}

/// What a module id belongs to.
enum Owner<'a> {
    /// A library and the module's key in [`Compiled::modules`].
    Library(usize, Cow<'a, str>),
    /// An npm package. Its module ids are paths on disk.
    Package(usize),
}

/// The Rolldown plugin that resolves and loads every module of the graph.
#[derive(Debug)]
pub(crate) struct Host {
    pub(crate) root: PathBuf,
    graph: Graph,
    /// Same order as `graph.libraries`.
    compiled: Vec<RwLock<Compiled>>,
    /// File on disk to the library and the logical path of each source that is not compiled.
    sources: HashMap<PathBuf, (usize, String)>,
    /// Sources that changed and do not compile.
    outdated: Mutex<BTreeSet<(usize, String)>>,
    is_stale: AtomicBool,
    needs_restart_on_update: AtomicBool,
    registry: Registry,
    purpose: Purpose,
    label: String,
    fail_on_warnings: bool,
    /// npm package directory to its position in `graph.packages`.
    packages: HashMap<PathBuf, usize>,
    npm: NpmResolver,
    /// Entry name to module id.
    pub(crate) entries: BTreeMap<String, String>,
    platform: Platform,
    mode: Mode,
    format: Format,
    sourcemap: bool,
    pub(crate) css: css::Output,
    pub(crate) stylesheet_names: StylesheetNames,
    /// Whether entries without styles have an empty stylesheet.
    pub(crate) has_stable_stylesheets: bool,
    pub(crate) omits_css: bool,
    /// Whether dynamic imports load their stylesheets, instead of the page with the entry.
    pub(crate) splits_styles: bool,
    /// Stylesheets that were parsed, by module id.
    pub(crate) stylesheets: Mutex<HashMap<String, Arc<Stylesheet>>>,
    pub(crate) style_files: Mutex<Option<Arc<StyleFiles>>>,
    /// Shared with the bundle's plugins.
    pub(crate) output: BundleState,
    allow_node_builtins: bool,
    /// Output paths of static files, which code can reach by URL.
    static_files: BTreeSet<String>,
    /// Whether all code is at the top of the output, so that URLs relative to it are the same.
    is_output_flat: bool,
    /// Id of each module that a bundle plugin provides to the name of that plugin.
    virtual_modules: Mutex<HashMap<String, String>>,
    /// Chunk name to what bundle plugins add to it.
    added: Mutex<HashMap<ArcStr, Added>>,
}

/// Templates of the paths of stylesheets.
#[derive(Debug)]
pub(crate) struct StylesheetNames {
    pub entry: String,
    pub chunk: String,
}

impl StylesheetNames {
    fn new(bundle: &Bundle) -> StylesheetNames {
        let names = &bundle.filenames;
        StylesheetNames {
            entry: names.stylesheet.clone().unwrap_or_else(|| "[name].css".into()),
            chunk: names.stylesheet_chunk.clone().unwrap_or_else(|| "chunk-[hash].css".into()),
        }
    }
}

/// Text around a chunk. Rolldown minifies the banners and footers of plugins, which removes
/// comments, so the host collects them and passes them on as text to add afterwards.
#[derive(Clone, Debug, Default)]
pub(crate) struct Added {
    pub banner: Option<String>,
    pub footer: Option<String>,
}

impl Host {
    pub(crate) fn describe(&self, errors: &[BuildDiagnostic]) -> Error {
        anyhow!("{}: {}", self.label, render(errors, &self.root))
    }

    /// Checks what Rolldown linked.
    pub(crate) fn finish(
        &self,
        outputs: Vec<Output>,
        warnings: Vec<BuildDiagnostic>,
    ) -> Result<Linked> {
        let (unresolved, warnings): (Vec<_>, Vec<_>) = warnings
            .into_iter()
            .partition(|warning| matches!(warning.kind(), EventKind::UnresolvedImport));
        ensure!(unresolved.is_empty(), self.describe(&unresolved));
        ensure!(warnings.is_empty() || !self.fail_on_warnings, self.describe(&warnings));
        if !warnings.is_empty() {
            eprintln!("warning: {}", self.describe(&warnings));
        }
        self.check_peers(&outputs).with_context(|| self.label.clone())?;
        let mut names = HashSet::new();
        for output in &outputs {
            let name = output.filename();
            ensure!(names.insert(name), "{}: two outputs are called {name}", self.label);
        }
        let has_dynamic_styles =
            lock(&self.style_files).as_ref().is_some_and(|styles| !styles.dynamic.is_empty());
        Ok(Linked { outputs, stylesheets: self.output.stylesheets(), has_dynamic_styles })
    }

    /// Reads a source that changed on disk again. Fails until every changed source compiles, even if
    /// another one was edited since.
    fn update(&self, file: &Path) -> Result<()> {
        let file = normalize_key(file);
        let is_package_manifest = file.file_name().is_some_and(|name| name == "package.json")
            && file.ancestors().any(|parent| self.packages.contains_key(parent));
        if is_package_manifest || self.needs_restart_on_update.load(Ordering::Relaxed) {
            self.is_stale.store(true, Ordering::Relaxed);
            return Ok(());
        }
        *lock(&self.style_files) = None;
        lock(&self.stylesheets).clear();
        lock(&self.added).clear();
        self.output.forget_emitted();
        let mut outdated = lock(&self.outdated);
        outdated.extend(self.sources.get(&file).cloned());
        while let Some((index, path)) = outdated.first().cloned() {
            let library = &self.graph.libraries[index];
            let mut compiled = self.compiled[index].write().unwrap_or_else(PoisonError::into_inner);
            let before = (
                compiled.collected.clone(),
                compiled.virtual_imports.clone(),
                virtual_modules(&compiled),
            );
            compile_again(
                &self.root,
                library,
                self.mode,
                &self.registry,
                self.purpose,
                &path,
                &mut compiled,
            )
            .with_context(|| format!("{}: {path}", library.id))?;
            if before
                != (
                    compiled.collected.clone(),
                    compiled.virtual_imports.clone(),
                    virtual_modules(&compiled),
                )
            {
                self.is_stale.store(true, Ordering::Relaxed);
            }
            outdated.pop_first();
        }
        Ok(())
    }

    /// Whether an edit changed what plugins were given when the link was prepared, or a module that is
    /// not a file, so that only preparing it again helps.
    pub(crate) fn is_stale(&self) -> bool {
        self.is_stale.load(Ordering::Relaxed)
    }

    fn library(&self, index: usize) -> RwLockReadGuard<'_, Compiled> {
        self.compiled[index].read().unwrap_or_else(PoisonError::into_inner)
    }

    fn new(root: &Path, bundle: &Bundle, registry: &Registry) -> Result<Host> {
        let root = normalize_key(root);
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
        let purpose = Purpose::Link { sourcemap: bundle.sourcemap.is_some() };
        let compile = |library| load_or_compile(&root, library, bundle.mode, registry, purpose);
        let compiled =
            graph.libraries.par_iter().map(compile).map(|compiled| compiled.map(RwLock::new));
        let compiled = compiled.collect::<Result<_>>()?;
        let raw =
            graph.libraries.iter().enumerate().filter(|(_, library)| library.compiled.is_none());
        let sources = raw.flat_map(|(index, library)| {
            let srcs = library.srcs.iter().filter(|(path, _)| !is_declaration(path));
            let root = root.as_path();
            srcs.map(move |(path, file)| (normalize_key(&root.join(file)), (index, path.clone())))
        });
        let sources = sources.collect();
        let packages = graph.packages.iter().enumerate();
        let packages = packages
            .map(|(index, package)| (normalize_key(&root.join(&package.directory)), index))
            .collect();
        let npm = NpmResolver::new(
            &root,
            &graph.packages,
            bundle.platform,
            bundle.mode,
            bundle.allow_node_builtins,
        );
        let static_files = static_files(&root, bundle)?.into_iter().map(|(path, _)| path).collect();
        let mut host = Host {
            root,
            graph,
            compiled,
            sources,
            outdated: Mutex::default(),
            is_stale: AtomicBool::default(),
            needs_restart_on_update: AtomicBool::default(),
            registry: registry.clone(),
            purpose,
            label: bundle.label.clone(),
            fail_on_warnings: bundle.fail_on_warnings,
            packages,
            npm,
            platform: bundle.platform,
            mode: bundle.mode,
            entries: BTreeMap::new(),
            format: bundle.format,
            css: css_output(bundle)?,
            stylesheet_names: StylesheetNames::new(bundle),
            has_stable_stylesheets: bundle.stable_stylesheets,
            omits_css: bundle.omit_css,
            splits_styles: splits_styles(bundle),
            stylesheets: Mutex::default(),
            style_files: Mutex::default(),
            output: BundleState::default(),
            sourcemap: bundle.sourcemap.is_some(),
            allow_node_builtins: bundle.allow_node_builtins,
            static_files,
            is_output_flat: is_output_flat(bundle),
            virtual_modules: Mutex::default(),
            added: Mutex::default(),
        };
        host.entries = host.entry_ids(bundle)?;
        Ok(host)
    }

    fn entry_ids(&self, bundle: &Bundle) -> Result<BTreeMap<String, String>> {
        let entry = |(name, entry): (&String, &Entry)| {
            let node = self.graph.node(&entry.library);
            let node = node.with_context(|| format!("unknown entry {}", entry.library))?;
            let target = match (node, &entry.path) {
                (Node::Library(library), Some(path)) => {
                    Target::File { library, path: path.clone() }
                }
                _ => self.graph.resolve_export(node, ".".into(), &entry.library)?,
            };
            let module = self.locate(target, false)?.context("entry not found")?;
            Ok((name.clone(), module.id.to_string()))
        };
        bundle.entries.iter().map(entry).collect()
    }

    fn id(&self, path: &str) -> String {
        normalize_key(&self.root.join(path)).to_string_lossy().into_owned()
    }

    fn owner<'a>(&self, id: &'a str) -> Option<Owner<'a>> {
        if let Some(rest) = id.strip_prefix(VIRTUAL) {
            let (library, name) = rest.split_once('|')?;
            return match self.graph.node(library)? {
                Node::Library(library) => Some(Owner::Library(library, Cow::Borrowed(name))),
                Node::Package(_) => None,
            };
        }
        let normalized = normalize_key(Path::new(id));
        if let Some(package) = normalized.ancestors().find_map(|parent| self.packages.get(parent)) {
            return Some(Owner::Package(*package));
        }
        let path = normalized.strip_prefix(&self.root).ok()?.to_str()?;
        Some(Owner::Library(self.graph.owner(path)?, Cow::Owned(path.to_string())))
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
        if self.owner(id).is_some() || id == IGNORED {
            self.needs_restart_on_update.store(true, Ordering::Relaxed);
            bail!("plugin `{plugin}` resolved an import to {id}, which it does not own");
        }
        let mut modules = lock(&self.virtual_modules);
        let owner = modules.entry(id.into()).or_insert_with(|| plugin.into());
        if owner != plugin {
            self.needs_restart_on_update.store(true, Ordering::Relaxed);
            bail!("plugins `{owner}` and `{plugin}` both provide `{id}`");
        }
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
        let mut added = lock(&self.added);
        let place = place(added.entry(chunk.clone()).or_default());
        *place =
            Some(place.take().map_or_else(|| text.clone(), |before| format!("{before}\n{text}")));
    }

    /// What plugins added to `chunk`.
    pub(crate) fn added_to_chunk(&self, chunk: &ArcStr) -> Added {
        let added = lock(&self.added);
        added.get(chunk).cloned().unwrap_or_default()
    }

    /// Whether the module `id` matches what `group` lists; a group that lists nothing has them all.
    pub(crate) fn is_in_group(&self, id: &str, group: &ChunkGroup) -> bool {
        if group.packages.is_empty() && group.files.is_empty() {
            return true;
        }
        match self.owner(id) {
            Some(Owner::Library(library, path)) => matches_any(
                &group.files,
                cell_relative_path(&self.graph.libraries[library].id, &path),
            ),
            Some(Owner::Package(package)) => {
                matches_any(&group.packages, &self.graph.packages[package].name)
            }
            None => false,
        }
    }

    fn rebase_source(&self, source: &str) -> String {
        if Path::new(source).is_absolute()
            || source.starts_with(VIRTUAL)
            || source.starts_with('\0')
            || has_url_scheme(source)
        {
            return source.to_string();
        }
        normalize_key(&self.root.join(source)).to_string_lossy().into_owned()
    }

    /// How the source map at `map` names a file given relative to it: like imports do, so that maps
    /// do not depend on where the project and the build's own directories are.
    pub(crate) fn source_name(&self, source: &str, map: &str) -> String {
        let path = Path::new(map).parent().unwrap_or(Path::new("")).join(source);
        let path = normalize(&path);
        let package = path.ancestors().find_map(|parent| {
            let package = &self.graph.packages[*self.packages.get(parent)?];
            Some(format!(
                "node_modules/{}/{}",
                package.name,
                path.strip_prefix(parent).ok()?.display()
            ))
        });
        let relative = || Some(path.strip_prefix(&self.root).ok()?.display().to_string());
        package.or_else(relative).unwrap_or_else(|| source.to_string())
    }

    /// Name of the bundle plugin that provides the module `id`.
    pub(crate) fn virtual_module_owner(&self, id: &str) -> Option<String> {
        let modules = lock(&self.virtual_modules);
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
                self.resolve_library_import(importer, &path, specifier, is_require)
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
        if let Some(name) = self.library(importer).virtual_imports.get(specifier) {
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

    /// Resolves the file in `new URL(url, import.meta.url)`, which may also be a static file.
    fn resolve_url(&self, importer: &str, url: &str) -> Result<Option<HookResolveIdOutput>> {
        if url.starts_with(['/', '#', '?']) || has_url_scheme(url) {
            return Ok(Some(external(url)));
        }
        let relative = if is_relative(url) { url } else { &format!("./{url}") };
        let path = relative.trim_start_matches("./");
        match self.resolve(importer, relative, ImportKind::NewUrl) {
            Err(_) if self.static_files.contains(path) => {
                ensure!(
                    self.is_output_flat,
                    "{importer}: `new URL(\"{url}\", import.meta.url)` names a static file, but \
                     `filenames` puts code in other directories"
                );
                Ok(Some(external(url)))
            }
            resolved => resolved,
        }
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
    fn module(&self, id: &str) -> Result<Option<Arc<CompiledModule>>> {
        match self.owner(id) {
            None => Ok(None),
            Some(Owner::Library(library, path)) => {
                let module = self.library(library).modules.get(path.as_ref()).cloned();
                Ok(Some(module.with_context(|| format!("no module {id}"))?))
            }
            Some(Owner::Package(_)) => {
                Ok(Some(Arc::new(read_package_module(id, self.mode, self.sourcemap)?)))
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

    /// Fails if a package that others expect to share, such as `react`, appears twice in `outputs`.
    fn check_peers(&self, outputs: &[Output]) -> Result<()> {
        let mut loaded = BTreeSet::new();
        for output in outputs {
            if let Output::Chunk(chunk) = output {
                for id in chunk.module_ids.iter().chain(&chunk.facade_module_id) {
                    if let Some(Owner::Package(package)) = self.owner(id) {
                        loaded.insert(package);
                    }
                }
            }
        }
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

    /// How the module `id` is loaded, without reading it.
    pub(crate) fn loader(&self, id: &str) -> Option<Loader> {
        match self.owner(id)? {
            Owner::Library(library, path) => {
                Some(self.library(library).modules.get(path.as_ref())?.loader)
            }
            Owner::Package(_) => Some(Loader::for_path(id)),
        }
    }

    /// The file behind a module that is copied into the output.
    pub(crate) fn binary_file(&self, id: &str) -> Result<Option<PathBuf>> {
        Ok(match self.module(id)?.as_deref() {
            Some(CompiledModule { content: Content::File(file), .. }) => Some(file.clone()),
            _ => None,
        })
    }

    fn text(&self, id: &str) -> Result<String> {
        match self.module(id)?.as_deref() {
            Some(CompiledModule { content: Content::Text(code, _), .. }) => Ok(code.clone()),
            _ => bail!("{id} is not a text file"),
        }
    }

    pub(crate) fn emit_file(
        &self,
        ctx: &PluginContext,
        file: &Path,
        name: &Path,
    ) -> Result<ArcStr> {
        let source = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        let name = name.file_name().map(|name| name.to_string_lossy().into_owned());
        let asset = EmittedAsset { name, source: StrOrBytes::Bytes(source), ..Default::default() };
        ctx.emit_file(asset, None, None)
    }
}

fn css_output(bundle: &Bundle) -> Result<css::Output> {
    let minify = bundle.minify.options();
    Ok(css::Output {
        compress: minify.as_ref().is_some_and(|options| options.compress),
        whitespace: minify.as_ref().is_some_and(|options| options.whitespace),
        drop_legal_comments: minify.is_some_and(|options| !options.legal_comments),
        browsers: css::browsers(&bundle.target)?,
    })
}

/// Only code in chunks of its own can load styles, and only on a page. Tests with a simulated DOM
/// have one that does not load files.
fn splits_styles(bundle: &Bundle) -> bool {
    bundle.format == Format::Esm
        && bundle.platform != Platform::Node
        && !bundle.single_file
        && !bundle.allow_node_builtins
}

fn is_output_flat(bundle: &Bundle) -> bool {
    let templates = [&bundle.filenames.entry, &bundle.filenames.chunk];
    let mut paths = templates.into_iter().flatten().chain(bundle.entries.keys());
    !paths.any(|path| path.contains('/'))
}

fn read_package_module(path: &str, mode: Mode, sourcemap: bool) -> Result<CompiledModule> {
    let loader = Loader::for_path(path);
    if loader == Loader::Url {
        let content = Content::File(PathBuf::from(path));
        return Ok(CompiledModule::new(loader, content));
    }
    let code = fs::read(path).with_context(|| format!("reading {path}"))?;
    let code = String::from_utf8_lossy(&code).into_owned();
    let is_typescript = is_plain_typescript(path);
    if loader != Loader::Code || is_typescript {
        let content = Content::Text(code, None);
        return Ok(CompiledModule { is_typescript, ..CompiledModule::new(loader, content) });
    }
    let module = Module { path: path.to_string(), code };
    compile_code(&EmitOptions::default(), &BTreeMap::new(), mode, module, sourcemap)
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

/// Splits `font.woff#iefix` into the file and the part browsers interpret.
pub(crate) fn split_url_suffix(url: &str) -> (&str, &str) {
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
        HookUsage::ResolveId
            | HookUsage::Load
            | HookUsage::ResolveFileUrl
            | HookUsage::RenderChunk
            | HookUsage::GenerateBundle
            | HookUsage::BuildStart
            | HookUsage::WatchChange
            | HookUsage::HotUpdate
    }

    /// Rolldown does not watch what a plugin loads. Files of packages follow when they are loaded.
    async fn build_start(
        &self,
        ctx: &PluginContext,
        _args: &HookBuildStartArgs<'_>,
    ) -> HookNoopReturn {
        for file in self.sources.keys() {
            ctx.add_watch_file(&file.to_string_lossy());
        }
        Ok(())
    }

    async fn watch_change(
        &self,
        _ctx: &PluginContext,
        path: &str,
        _event: WatcherChangeKind,
    ) -> HookNoopReturn {
        self.update(Path::new(path))
    }

    async fn hot_update(
        &self,
        _ctx: &PluginContext,
        args: &HookHotUpdateArgs,
    ) -> HookHotUpdateReturn {
        let source = self.sources.get(&normalize_key(Path::new(args.file.as_str())));
        let id = source.map(|(_, path)| self.id(path));
        Ok(id.filter(|id| *id != args.file.as_str()).map(|id| vec![id.into()]))
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        match args.importer {
            // URLs are relative even without `./`.
            Some(importer) if args.kind == ImportKind::NewUrl => {
                self.resolve_url(importer, args.specifier)
            }
            Some(importer) => self.resolve(importer, args.specifier, args.kind),
            // Entries are ids produced by `entries`, and files that changed have their path on disk.
            None => {
                if !args.is_entry {
                    return Ok(None);
                }
                if let Some((_, path)) = self.sources.get(&normalize_key(Path::new(args.specifier)))
                {
                    return Ok(Some(HookResolveIdOutput::from_id(self.id(path))));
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
        if let Some(Owner::Package(package)) = self.owner(args.id) {
            ctx.add_watch_file(args.id);
            let manifest = normalize_key(
                &self.root.join(&self.graph.packages[package].directory).join("package.json"),
            );
            ctx.add_watch_file(&manifest.to_string_lossy());
        }
        // `new URL("…", import.meta.url)` in a bundle with `url_assets`.
        let is_url = matches!(args.asserted_module_type, Some(ModuleType::Asset));
        ensure!(
            !is_url || matches!((&module.content, module.loader), (Content::File(_), Loader::Url)),
            "{}: only files that are copied into the output can be used with `new URL`",
            args.id
        );
        let (code, module_type, map) = match (&module.content, module.loader) {
            (Content::Text(code, _), Loader::Code) if module.is_typescript => {
                (code.clone(), ModuleType::Ts, None)
            }
            (Content::Text(code, map), Loader::Code) => {
                let map = map.as_deref().cloned().map(|mut map| {
                    let sources: Vec<_> =
                        map.get_sources().map(|source| self.rebase_source(source)).collect();
                    map.set_sources(sources);
                    map
                });
                (code.clone(), self.code_type(args.id), map)
            }
            (Content::Text(code, _), Loader::Json) => (code.clone(), ModuleType::Json, None),
            (Content::Text(..), Loader::Css) => {
                let sheet = self.stylesheet(args.id)?;
                for file in &sheet.files {
                    ctx.add_watch_file(&file.to_string_lossy());
                }
                let code = if args.id.ends_with(".module.css") {
                    css::classes_module(&sheet.classes)
                } else {
                    String::new()
                };
                (code, ModuleType::Js, None)
            }
            (Content::Text(code, _), _) => (code.clone(), ModuleType::Text, None),
            (Content::File(file), Loader::DataUrl) => {
                (data_url_module(file, args.id)?, ModuleType::Js, None)
            }
            (Content::File(file), _) => {
                let reference = self.emit_file(&ctx, file, Path::new(args.id))?;
                ctx.associate_module_with_file_ref(args.id, &reference);
                let code = format!("export default import.meta.ROLLDOWN_FILE_URL_{reference};\n");
                (code, ModuleType::Js, None)
            }
        };
        Ok(Some(HookLoadOutput {
            code: code.into(),
            map,
            module_type: Some(module_type),
            // The reference to the file is enough; nothing imports the module.
            side_effects: is_url.then_some(HookSideEffects::False),
            ..Default::default()
        }))
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        Some(BEFORE_BUNDLE_PLUGINS)
    }

    /// Rolldown finds files relative to `import.meta.url`, which scripts do not have.
    async fn resolve_file_url(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveFileUrlArgs<'_>,
    ) -> HookResolveFileUrlReturn {
        let is_script = self.format == Format::Iife && self.platform != Platform::Node;
        let path = serde_json::to_string(args.relative_path)?;
        Ok(is_script.then(|| {
            format!(
                "new URL({path}, document.currentScript && document.currentScript.src || document.baseURI).href"
            )
        }))
    }

    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        self.load_styles_first(ctx, args)
    }

    fn render_chunk_meta(&self) -> Option<PluginHookMeta> {
        Some(BEFORE_BUNDLE_PLUGINS)
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        let styles = self.style_files(ctx, iter::empty())?;
        self.output.set_stylesheets(&styles.entries);
        // Added directly rather than emitted, so later plugins see them.
        args.bundle.extend(styles.outputs());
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

fn has_url_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let mut bytes = scheme.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

fn data_url_module(file: &Path, name: &str) -> Result<String> {
    let content = fs::read(file)?;
    let mime = match crate::manifest::extension(name) {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    let base64 = format!("data:{mime};base64,{}", BASE64_STANDARD.encode(&content));
    let text =
        (mime == "image/svg+xml").then(|| format!("data:{mime},{}", percent_encode(&content)));
    let url = text.filter(|text| text.len() < base64.len()).unwrap_or(base64);
    Ok(format!("export default {};\n", serde_json::to_string(&url)?))
}

/// Encodes what would end or break a URL in CSS, with or without quotes, in HTML, or in a `srcset`.
fn percent_encode(content: &[u8]) -> String {
    let encode = |byte: &u8| match byte {
        0..=b' '
        | b'"'
        | b'#'
        | b'%'
        | b'&'
        | b'\''
        | b'('
        | b')'
        | b','
        | b'\\'
        | b'`'
        | 0x7f.. => {
            format!("%{byte:02X}")
        }
        _ => char::from(*byte).to_string(),
    };
    content.iter().map(encode).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn host_normalizes_root_source_and_package_paths() {
        // Arrange: a project whose root, source, and package directory contain `.` and `..`.
        let temp = tempdir().unwrap();
        let workspace = temp.path().join("workspace");
        let cell = temp.path().join("cell");
        fs::create_dir_all(workspace.join("app")).unwrap();
        fs::create_dir_all(cell.join("pkg")).unwrap();
        fs::write(workspace.join("app/main.ts"), "export const x = 1;\n").unwrap();
        fs::write(cell.join("pkg/index.js"), "export const y = 2;\n").unwrap();
        fs::write(cell.join("pkg/package.json"), r#"{"name":"pkg","main":"index.js"}"#).unwrap();
        let bundle: Bundle = serde_json::from_value(serde_json::json!({
            "label": "//app:bundle",
            "mode": "production",
            "libraries": [{
                "id": "//app",
                "srcs": {"app/main.ts": "./app/main.ts"},
                "exports": {".": "app/main.ts"},
                "platforms": ["browser"],
            }],
            "packages": [{
                "id": "//cell:pkg",
                "name": "pkg",
                "directory": "../cell/pkg",
                "deps": {},
                "exports": {".": "index.js"},
            }],
            "entries": {"app": {"library": "//app"}},
        }))
        .unwrap();
        let raw_root = workspace.join("nested/..");

        // Act: construct the host with the non-normalized root and inspect normalized paths.
        let host = Host::new(&raw_root, &bundle, &Registry::default()).unwrap();
        let source_key = workspace.join("app/main.ts");
        let package_file = cell.join("pkg/index.js");
        let source_name = host.source_name(
            "../../cell/pkg/index.js",
            &workspace.join("app/main.mjs.map").to_string_lossy(),
        );

        // Assert: package and source maps match normalized filesystem paths.
        assert_eq!(host.root, workspace);
        assert!(host.sources.contains_key(&source_key));
        assert!(host.packages.contains_key(&cell.join("pkg")));
        assert!(matches!(host.owner(&package_file.to_string_lossy()), Some(Owner::Package(0))));
        assert!(matches!(host.owner(&source_key.to_string_lossy()), Some(Owner::Library(0, _))));
        assert_eq!(source_name, "node_modules/pkg/index.js");
    }

    #[test]
    fn host_owner_normalizes_library_path_for_collision_check() {
        // Arrange: a host owning `app/main.ts`.
        let temp = tempdir().unwrap();
        let workspace = temp.path().join("workspace");
        fs::create_dir_all(workspace.join("app")).unwrap();
        fs::write(workspace.join("app/main.ts"), "export const x = 1;\n").unwrap();
        let bundle: Bundle = serde_json::from_value(serde_json::json!({
            "label": "//app:bundle",
            "mode": "production",
            "libraries": [{
                "id": "//app",
                "srcs": {"app/main.ts": "app/main.ts"},
                "exports": {".": "app/main.ts"},
                "platforms": ["browser"],
            }],
            "packages": [],
            "entries": {"app": {"library": "//app"}},
        }))
        .unwrap();
        let host = Host::new(&workspace, &bundle, &Registry::default()).unwrap();
        let unnormalized = workspace.join("sub/../app/main.ts").to_string_lossy().into_owned();

        // Act: inspect ownership and try to claim the unnormalized path as a virtual module.
        let owner = host.owner(&unnormalized);
        let error = host.add_virtual_module(&unnormalized, "evil").unwrap_err().to_string();

        // Assert: normalized ownership is detected and blocks virtual module shadowing.
        assert!(matches!(owner, Some(Owner::Library(0, ref path)) if path == "app/main.ts"));
        assert!(error.contains("which it does not own"), "{error}");
    }
}
