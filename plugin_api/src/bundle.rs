//! The interface of bundle plugins: the hooks of Rolldown that cannot change the code of libraries.

use anyhow::{Result, anyhow, ensure};
use rolldown_common::{EmittedAsset, ModuleInfo, ResolvedId};
use rolldown_plugin::{
    HookAddonArgs, HookGenerateBundleArgs, HookInjectionOutputReturn, HookLoadArgs, HookLoadReturn,
    HookNoopReturn, HookRenderChunkArgs, HookRenderChunkReturn, HookResolveIdArgs,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, PluginHookMeta, SharedLoadPluginContext,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Shapes the output of a bundle.
///
/// The hooks work as in Rolldown, whose types they use. The host only passes on imports of the
/// `virtual_modules` of the `rolldown_plugin`, and adds banners and footers after minifying.
pub trait BundlePlugin: Debug + Send + Sync + 'static {
    /// The hooks to call.
    fn register_hook_usage(&self) -> HookUsage;

    fn resolve_id(
        &self,
        _ctx: &BundleContext,
        _args: &HookResolveIdArgs<'_>,
    ) -> impl Future<Output = HookResolveIdReturn> + Send {
        async { Ok(None) }
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        None
    }

    fn load(
        &self,
        _ctx: &BundleContext,
        _args: &HookLoadArgs<'_>,
    ) -> impl Future<Output = HookLoadReturn> + Send {
        async { Ok(None) }
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        None
    }

    fn render_chunk(
        &self,
        _ctx: &BundleContext,
        _args: &HookRenderChunkArgs<'_>,
    ) -> impl Future<Output = HookRenderChunkReturn> + Send {
        async { Ok(None) }
    }

    fn render_chunk_meta(&self) -> Option<PluginHookMeta> {
        None
    }

    fn generate_bundle(
        &self,
        _ctx: &BundleContext,
        _args: &mut HookGenerateBundleArgs<'_>,
    ) -> impl Future<Output = HookNoopReturn> + Send {
        async { Ok(()) }
    }

    fn generate_bundle_meta(&self) -> Option<PluginHookMeta> {
        None
    }

    fn banner(
        &self,
        _ctx: &BundleContext,
        _args: &HookAddonArgs,
    ) -> impl Future<Output = HookInjectionOutputReturn> + Send {
        async { Ok(None) }
    }

    fn banner_meta(&self) -> Option<PluginHookMeta> {
        None
    }

    fn footer(
        &self,
        _ctx: &BundleContext,
        _args: &HookAddonArgs,
    ) -> impl Future<Output = HookInjectionOutputReturn> + Send {
        async { Ok(None) }
    }

    fn footer_meta(&self) -> Option<PluginHookMeta> {
        None
    }
}

/// What the host and the plugins of one bundle share.
#[derive(Clone, Debug, Default)]
pub struct BundleState(Arc<Mutex<Shared>>);

#[derive(Debug, Default)]
struct Shared {
    /// Names of the files that plugins emitted.
    emitted: BTreeSet<String>,
    stylesheets: BTreeMap<String, Vec<String>>,
}

impl BundleState {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Rolldown keeps only one of two emitted files with the same name, without an error.
    fn claim_name(&self, name: &str) -> Result<()> {
        let is_new = self.shared().emitted.insert(name.into());
        ensure!(is_new, "a file called `{name}` was already emitted");
        Ok(())
    }

    /// Lets plugins emit the same files again when the bundle is linked again. For the host.
    pub fn forget_emitted(&self) {
        self.shared().emitted.clear();
    }

    /// Entry name to its stylesheets, in the order in which a page loads them.
    pub fn stylesheets(&self) -> BTreeMap<String, Vec<String>> {
        self.shared().stylesheets.clone()
    }

    /// For the host.
    pub fn set_stylesheets(&self, stylesheets: &BTreeMap<String, Vec<String>>) {
        self.shared().stylesheets = stylesheets.clone();
    }
}

/// What a bundle plugin's hooks can do in the bundle.
pub struct BundleContext {
    inner: PluginContext,
    state: BundleState,
}

impl BundleContext {
    /// Adds a file to the output, returning a reference to it.
    ///
    /// A `file_name` is used as it is and must be unique. A `name` gets a hash that makes it so.
    pub fn emit_file(&self, asset: EmittedAsset) -> Result<String> {
        if let Some(name) = &asset.file_name {
            self.state.claim_name(name)?;
        }
        Ok(self.inner.emit_file(asset, None, None)?.to_string())
    }

    /// Output paths of the stylesheets of an entry, in the order in which a page loads them. They are
    /// known in `generate_bundle`.
    pub fn stylesheets(&self, entry: &str) -> Vec<String> {
        self.state.shared().stylesheets.get(entry).cloned().unwrap_or_default()
    }

    /// The path in the output of the file behind a reference.
    pub fn get_file_name(&self, reference: &str) -> Result<String> {
        Ok(self.inner.get_file_name(reference)?.to_string())
    }

    /// Resolves an import as the bundle does.
    pub async fn resolve(&self, specifier: &str, importer: Option<&str>) -> Result<ResolvedId> {
        let resolved = self.inner.resolve(specifier, importer, None).await?;
        resolved.map_err(|error| anyhow!("cannot resolve `{specifier}`: {error}"))
    }

    pub fn get_module_info(&self, module_id: &str) -> Option<Arc<ModuleInfo>> {
        self.inner.get_module_info(module_id)
    }

    /// Ids of all modules in the bundle.
    pub fn get_module_ids(&self) -> Vec<String> {
        self.inner.get_module_ids().iter().map(ToString::to_string).collect()
    }
}

/// Makes a bundle plugin usable by Rolldown.
#[derive(Debug)]
pub(crate) struct Adapter<P> {
    pub name: &'static str,
    pub plugin: P,
    pub state: BundleState,
}

impl<P> Adapter<P> {
    fn context(&self, ctx: &PluginContext) -> BundleContext {
        BundleContext { inner: ctx.clone(), state: self.state.clone() }
    }
}

impl<P: BundlePlugin> Plugin for Adapter<P> {
    fn name(&self) -> Cow<'static, str> {
        self.name.into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        self.plugin.register_hook_usage()
    }

    async fn resolve_id(
        &self,
        ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        self.plugin.resolve_id(&self.context(ctx), args).await
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.resolve_id_meta()
    }

    async fn load(&self, ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        self.plugin.load(&self.context(&ctx), args).await
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.load_meta()
    }

    async fn render_chunk(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        self.plugin.render_chunk(&self.context(ctx), args).await
    }

    fn render_chunk_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.render_chunk_meta()
    }

    async fn generate_bundle(
        &self,
        ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        self.plugin.generate_bundle(&self.context(ctx), args).await
    }

    fn generate_bundle_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.generate_bundle_meta()
    }

    async fn banner(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        self.plugin.banner(&self.context(ctx), args).await
    }

    fn banner_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.banner_meta()
    }

    async fn footer(&self, ctx: &PluginContext, args: &HookAddonArgs) -> HookInjectionOutputReturn {
        self.plugin.footer(&self.context(ctx), args).await
    }

    fn footer_meta(&self) -> Option<PluginHookMeta> {
        self.plugin.footer_meta()
    }
}
