//! Plugin SDK: library plugins shape one library's modules, bundle plugins shape the output.

use crate::link::VIRTUAL;
use crate::manifest::{Bundle, Library, Mode, PluginUse};
use anyhow::{Context, Result, anyhow, ensure};
use rolldown_plugin::{
    HookAddonArgs, HookGenerateBundleArgs, HookInjectionOutputReturn, HookLoadArgs, HookLoadReturn,
    HookNoopReturn, HookRenderChunkArgs, HookRenderChunkReturn, HookResolveIdArgs,
    HookResolveIdReturn, HookUsage, Pluginable, SharedLoadPluginContext,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::Arc;

pub use rolldown_common::{Output, OutputAsset, OutputChunk};
pub use rolldown_plugin::{self as rolldown, Plugin as BundlePlugin, PluginContext};

/// A module while its library's plugins run.
#[derive(Clone, Debug)]
pub struct Module {
    /// Logical path, or the virtual module name for modules created by `resolve`.
    pub path: String,
    pub code: String,
}

/// Changes how one library's own modules are built.
///
/// The host only ever passes files owned by the library the plugin is attached to, and runs it
/// the same way whether the library is compiled ahead of time or during the final link.
pub trait LibraryPlugin: Send + Sync {
    /// Globs of the files this plugin works on. A pattern set that matches none of the library's
    /// files fails the build. Leave empty for plugins that only provide virtual modules.
    fn files(&self) -> Vec<String> {
        Vec::new()
    }

    /// Claims `specifier` as a virtual module, returning its name.
    fn resolve(&self, _specifier: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// Provides TypeScript or JavaScript for a virtual module or a file matched by `files`.
    fn load(&self, _path: &str) -> Result<Option<String>> {
        Ok(None)
    }

    fn transform(&self, _module: &mut Module) -> Result<()> {
        Ok(())
    }

    /// Extracts data for the bundle plugin registered under the same name.
    fn collect(&self, _module: &Module) -> Result<Option<Value>> {
        Ok(None)
    }
}

/// Data returned by [`LibraryPlugin::collect`], in dependency order and then path order.
#[derive(Clone, Debug, Default)]
pub struct Collected(pub Vec<(String, Value)>);

type LibraryFactory =
    Box<dyn Fn(&Map<String, Value>) -> Result<Box<dyn LibraryPlugin>> + Send + Sync>;
type BundleFactory = Box<
    dyn Fn(&Map<String, Value>, Collected, BundleImports) -> Result<Arc<dyn Pluginable>>
        + Send
        + Sync,
>;
/// Specifiers that libraries leave for the bundle's plugins to provide.
type BundleImports = Arc<BTreeSet<String>>;

/// Plugins linked into this runner, looked up by name.
#[derive(Default)]
pub struct Registry {
    library: BTreeMap<&'static str, LibraryFactory>,
    bundle: BTreeMap<&'static str, BundleFactory>,
}

impl Registry {
    /// Registers a library plugin configured by deserializing its options.
    pub fn library<P: LibraryPlugin + DeserializeOwned + 'static>(&mut self, name: &'static str) {
        self.library.insert(name, Box::new(|options| Ok(Box::new(parse_options::<P>(options)?))));
    }

    /// Registers a bundle plugin built from its options and the data its library side collected.
    pub fn bundle<O: DeserializeOwned + 'static, P: BundlePlugin>(
        &mut self,
        name: &'static str,
        create: fn(O, Collected) -> P,
    ) {
        self.bundle.insert(
            name,
            Box::new(move |options, collected, imports| {
                let plugin = create(parse_options(options)?, collected);
                Ok(Arc::new(BundleScope { plugin, imports }))
            }),
        );
    }

    pub(crate) fn library_plugins(
        &self,
        library: &Library,
        mode: Mode,
    ) -> Result<Vec<(String, Box<dyn LibraryPlugin>)>> {
        active(&library.plugins, mode)
            .map(|used| {
                let factory = find(&self.library, used, &library.id, "library")?;
                let plugin = factory(&used.options)
                    .with_context(|| format!("{}: plugin `{}`", library.id, used.name))?;
                Ok((used.name.clone(), plugin))
            })
            .collect()
    }

    pub(crate) fn bundle_plugins(
        &self,
        bundle: &Bundle,
        mut collected: BTreeMap<String, Collected>,
    ) -> Result<Vec<Arc<dyn Pluginable>>> {
        let label = &bundle.label;
        let libraries = bundle.libraries.iter();
        let imports: BundleImports =
            Arc::new(libraries.flat_map(|library| library.bundle_imports.clone()).collect());
        let created = active(&bundle.plugins, bundle.mode)
            .map(|used| {
                let factory = find(&self.bundle, used, label, "bundle")?;
                let data = collected.remove(&used.name).unwrap_or_default();
                factory(&used.options, data, Arc::clone(&imports))
                    .with_context(|| format!("{label}: plugin `{}`", used.name))
            })
            .collect::<Result<_>>()?;
        ensure!(
            collected.is_empty(),
            "{label}: libraries collect data for {:?}, but the bundle does not attach those plugins",
            collected.keys().collect::<Vec<_>>()
        );
        Ok(created)
    }
}

fn active(plugins: &[PluginUse], mode: Mode) -> impl Iterator<Item = &PluginUse> {
    plugins.iter().filter(move |used| used.modes.contains(&mode))
}

fn find<'a, F>(
    factories: &'a BTreeMap<&'static str, F>,
    used: &PluginUse,
    owner: &str,
    kind: &str,
) -> Result<&'a F> {
    factories.get(used.name.as_str()).ok_or_else(|| {
        anyhow!(
            "{owner}: no {kind} plugin named `{}` in this `rolldown_cli` (it has {:?})",
            used.name,
            factories.keys().collect::<Vec<_>>()
        )
    })
}

fn parse_options<T: DeserializeOwned>(options: &Map<String, Value>) -> Result<T> {
    serde_json::from_value(Value::Object(options.clone())).context("invalid options")
}

/// Exposes only output hooks and virtual modules, so a bundle plugin cannot change library code.
///
/// The host plugin runs first and loads every library module, so `load` only sees virtual modules.
#[derive(Debug)]
struct BundleScope<P> {
    plugin: P,
    imports: BundleImports,
}

const BUNDLE_HOOKS: HookUsage = HookUsage::ResolveId
    .union(HookUsage::Load)
    .union(HookUsage::RenderChunk)
    .union(HookUsage::GenerateBundle)
    .union(HookUsage::Banner)
    .union(HookUsage::Footer);

impl<P: BundlePlugin> BundlePlugin for BundleScope<P> {
    fn name(&self) -> Cow<'static, str> {
        self.plugin.name()
    }

    fn register_hook_usage(&self) -> HookUsage {
        self.plugin.register_hook_usage() & BUNDLE_HOOKS
    }

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let from_bundle_module = args
            .importer
            .is_some_and(|importer| importer.starts_with('\0') && !importer.starts_with(VIRTUAL));
        if !from_bundle_module && !self.imports.contains(args.specifier) {
            return Ok(None);
        }
        self.plugin.resolve_id(ctx, args).await
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        self.plugin.load(ctx, args).await
    }

    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        self.plugin.render_chunk(ctx, args).await
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        self.plugin.generate_bundle(ctx, args).await
    }

    async fn banner(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        self.plugin.banner(ctx, args).await
    }

    async fn footer(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        self.plugin.footer(ctx, args).await
    }
}
