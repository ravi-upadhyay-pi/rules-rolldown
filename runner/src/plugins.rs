//! Creates the plugins that libraries and bundles attach, and limits what bundle plugins can do.

use crate::manifest::{Bundle, Library, Mode, PluginUse};
use crate::plugin::{Collected, LibraryPlugin, Registry};
use anyhow::{Context, Result, anyhow, ensure};
use rolldown_plugin::{
    HookAddonArgs, HookGenerateBundleArgs, HookInjectionOutputReturn, HookLoadArgs, HookLoadReturn,
    HookNoopReturn, HookRenderChunkArgs, HookRenderChunkReturn, HookResolveIdArgs,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, Pluginable, SharedLoadPluginContext,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Prefix of ids for virtual modules owned by a library.
pub const VIRTUAL: &str = "\0library:";

/// The plugins that `library` attaches in `mode`, by name.
pub fn library_plugins(
    registry: &Registry,
    library: &Library,
    mode: Mode,
) -> Result<Vec<(String, Box<dyn LibraryPlugin>)>> {
    active(&library.plugins, mode)
        .map(|used| {
            let factory = find(&registry.library, used, &library.id, "library")?;
            let plugin = factory(&used.options)
                .with_context(|| format!("{}: plugin `{}`", library.id, used.name))?;
            Ok((used.name.clone(), plugin))
        })
        .collect()
}

/// The plugins that `bundle` attaches, each given the data that libraries collected for it.
pub fn bundle_plugins(
    registry: &Registry,
    bundle: &Bundle,
    mut collected: BTreeMap<String, Collected>,
) -> Result<Vec<Arc<dyn Pluginable>>> {
    let label = &bundle.label;
    let libraries = bundle.libraries.iter();
    let imports: Arc<BTreeSet<String>> =
        Arc::new(libraries.flat_map(|library| library.bundle_imports.clone()).collect());
    let created = active(&bundle.plugins, bundle.mode)
        .map(|used| {
            let factory = find(&registry.bundle, used, label, "bundle")?;
            let data = collected.remove(&used.name).unwrap_or_default();
            let plugin = factory(&used.options, data)
                .with_context(|| format!("{label}: plugin `{}`", used.name))?;
            Ok(Arc::new(BundleScope { plugin, imports: Arc::clone(&imports) })
                as Arc<dyn Pluginable>)
        })
        .collect::<Result<_>>()?;
    ensure!(
        collected.is_empty(),
        "{label}: libraries collect data for {:?}, but the bundle does not attach those plugins",
        collected.keys().collect::<Vec<_>>()
    );
    Ok(created)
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

/// Exposes only output hooks and virtual modules, so a bundle plugin cannot change library code.
///
/// The host plugin runs first and loads every library module, so `load` only sees virtual modules.
#[derive(Debug)]
struct BundleScope {
    plugin: Arc<dyn Pluginable>,
    /// Specifiers that libraries leave for the bundle's plugins to provide.
    imports: Arc<BTreeSet<String>>,
}

const BUNDLE_HOOKS: HookUsage = HookUsage::ResolveId
    .union(HookUsage::Load)
    .union(HookUsage::RenderChunk)
    .union(HookUsage::GenerateBundle)
    .union(HookUsage::Banner)
    .union(HookUsage::Footer);

impl Plugin for BundleScope {
    fn name(&self) -> Cow<'static, str> {
        self.plugin.call_name()
    }

    fn register_hook_usage(&self) -> HookUsage {
        self.plugin.call_hook_usage() & BUNDLE_HOOKS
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
        self.plugin.call_resolve_id(ctx, args).await
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        self.plugin.call_load(ctx, args).await
    }

    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        self.plugin.call_render_chunk(ctx, args).await
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        // The trait object needs one lifetime for the arguments and the borrow of them.
        let mut args = HookGenerateBundleArgs {
            options: args.options,
            bundle: args.bundle,
            is_write: args.is_write,
        };
        self.plugin.call_generate_bundle(ctx, &mut args).await
    }

    async fn banner(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        self.plugin.call_banner(ctx, args).await
    }

    async fn footer(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        self.plugin.call_footer(ctx, args).await
    }
}
