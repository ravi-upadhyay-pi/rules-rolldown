//! Creates the plugins that libraries and bundles attach, and limits what bundle plugins can do.

use crate::link::Host;
use crate::manifest::{Bundle, Library, Mode, PluginUse, Tool};
use crate::plugin::{Collected, EmittedNames, HostContext, LibraryPlugin, Registry};
use anyhow::{Context, Result, anyhow, bail, ensure};
use rolldown_common::ResolvedExternal::Bool;
use rolldown_plugin::{
    HookAddonArgs, HookGenerateBundleArgs, HookInjectionOutputReturn, HookLoadArgs, HookLoadReturn,
    HookNoopReturn, HookRenderChunkArgs, HookRenderChunkReturn, HookResolveIdArgs,
    HookResolveIdOutput, HookResolveIdReturn, HookUsage, Plugin, PluginContext, PluginHookMeta,
    Pluginable, SharedLoadPluginContext,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Prefix of ids for virtual modules owned by a library.
pub const VIRTUAL: &str = "\0library:";

/// A library plugin with what the build says about it.
pub struct AttachedPlugin<'a> {
    pub used: &'a PluginUse,
    pub context: HostContext,
    pub plugin: Box<dyn LibraryPlugin>,
}

/// The plugins that `library` attaches in `mode`.
pub fn library_plugins<'a>(
    registry: &Registry,
    library: &'a Library,
    mode: Mode,
) -> Result<Vec<AttachedPlugin<'a>>> {
    active(&library.plugins, mode, &library.id)?
        .into_iter()
        .map(|used| {
            let factory = find(&registry.library, used, &library.id, "library")?;
            let describe = || format!("{}: plugin `{}`", library.id, used.name);
            let plugin = factory(&used.options).with_context(describe)?;
            Ok(AttachedPlugin {
                used,
                context: host_context(used, &EmittedNames::default()).with_context(describe)?,
                plugin,
            })
        })
        .collect()
}

/// The plugins that `bundle` attaches, each given the data that libraries collected for it.
pub fn bundle_plugins(
    registry: &Registry,
    bundle: &Bundle,
    mut collected: BTreeMap<String, Collected>,
    host: &Arc<Host>,
) -> Result<Vec<Arc<dyn Pluginable>>> {
    let label = &bundle.label;
    let names = EmittedNames::default();
    let created = active(&bundle.plugins, bundle.mode, label)?
        .into_iter()
        .map(|used| {
            let factory = find(&registry.bundle, used, label, "bundle")?;
            let data = collected.remove(&used.name).unwrap_or_default();
            let plugin = host_context(used, &names)
                .and_then(|context| factory(&used.options, data, context))
                .with_context(|| format!("{label}: plugin `{}`", used.name))?;
            Ok(Arc::new(BundleScope { plugin, used: used.clone(), host: Arc::clone(host) })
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

/// The plugins that run in `mode`, which must have different names.
fn active<'a>(plugins: &'a [PluginUse], mode: Mode, owner: &str) -> Result<Vec<&'a PluginUse>> {
    let active: Vec<_> = plugins.iter().filter(|used| used.modes.contains(&mode)).collect();
    let mut names = BTreeSet::new();
    for used in &active {
        ensure!(names.insert(&used.name), "{owner}: plugin `{}` is attached twice", used.name);
    }
    Ok(active)
}

fn host_context(used: &PluginUse, names: &EmittedNames) -> Result<HostContext> {
    let tool = |(name, tool): (&String, &Tool)| {
        let path = match tool {
            Tool::File(path) => path,
            Tool::Command(command) => single_program(name, command)?,
        };
        Ok((name.clone(), path.clone()))
    };
    let node = (!used.node.is_empty()).then(|| single_program("node", &used.node).cloned());
    Ok(HostContext::new(
        node.transpose()?,
        used.tools.iter().map(tool).collect::<Result<_>>()?,
        names.clone(),
    ))
}

fn single_program<'a>(name: &str, command: &'a [PathBuf]) -> Result<&'a PathBuf> {
    match command {
        [program] => Ok(program),
        _ => bail!("tool `{name}` must be a program without arguments, got {command:?}"),
    }
}

fn find<'a, F>(
    factories: &'a BTreeMap<&'static str, F>,
    used: &PluginUse,
    owner: &str,
    kind: &str,
) -> Result<&'a F> {
    factories.get(used.name.as_str()).ok_or_else(|| {
        anyhow!(
            "{owner}: no {kind} plugin named `{}` in this `rolldown_runner` (it has {:?})",
            used.name,
            factories.keys().collect::<Vec<_>>()
        )
    })
}

/// Exposes only output hooks and the plugin's own virtual modules, so a bundle plugin cannot change
/// the code of libraries and packages.
#[derive(Debug)]
struct BundleScope {
    plugin: Arc<dyn Pluginable>,
    used: PluginUse,
    host: Arc<Host>,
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
        let usage = self.plugin.call_hook_usage() & BUNDLE_HOOKS;
        if usage.contains(HookUsage::ResolveId) { usage | HookUsage::Load } else { usage }
    }

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        let is_allowed = self.used.claims(args.specifier)
            && args.importer.is_some_and(|id| self.host.allows_bundle_import(id, args.specifier));
        if !is_allowed {
            return Ok(None);
        }
        let resolved = self.plugin.call_resolve_id(ctx, args).await?;
        if let Some(HookResolveIdOutput { id, external: None | Some(Bool(false)), .. }) = &resolved
        {
            self.host.add_virtual_module(id, &self.used.name)?;
        }
        Ok(resolved)
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.call_resolve_id_meta()
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if self.host.virtual_module_owner(args.id).as_ref() != Some(&self.used.name) {
            return Ok(None);
        }
        // Without this, Rolldown would look for a file called like the module.
        let loaded = self.plugin.call_load(ctx, args).await?;
        ensure!(loaded.is_some(), "plugin `{}` did not load `{}`", self.used.name, args.id);
        Ok(loaded)
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.call_load_meta()
    }

    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        self.plugin.call_render_chunk(ctx, args).await
    }

    fn render_chunk_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.call_render_chunk_meta()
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

    fn generate_bundle_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.call_generate_bundle_meta()
    }

    async fn banner(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        let banner = self.plugin.call_banner(ctx, args).await?;
        self.host.add_to_chunk(&args.chunk.filename, banner, |added| &mut added.banner);
        Ok(None)
    }

    fn banner_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.call_banner_meta()
    }

    async fn footer(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        let footer = self.plugin.call_footer(ctx, args).await?;
        self.host.add_to_chunk(&args.chunk.filename, footer, |added| &mut added.footer);
        Ok(None)
    }

    fn footer_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.call_footer_meta()
    }
}
