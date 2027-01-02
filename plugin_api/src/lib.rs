//! What plugins are written against, without the runner that hosts them.
//!
//! Library plugins shape one library's modules, and bundle plugins shape the output.

mod bundle;

use crate::bundle::Adapter;
use anyhow::{Context, Result, ensure};
use rolldown_plugin::Pluginable;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use crate::bundle::{BundleContext, BundlePlugin, BundleState};
pub use rolldown_common::{EmittedAsset, Output, OutputAsset, OutputChunk, OutputFormat};
pub use rolldown_plugin as rolldown;

/// A module while its library's plugins run.
#[derive(Clone, Debug)]
pub struct Module {
    /// Logical path, or the virtual module name for modules created by `resolve`.
    pub path: String,
    pub code: String,
}

/// What the build provides to a plugin besides its options.
#[derive(Clone, Debug, Default)]
pub struct HostContext {
    node: Option<PathBuf>,
    tools: BTreeMap<String, PathBuf>,
    state: BundleState,
}

impl HostContext {
    /// Plugins of one bundle share `state`.
    pub fn new(
        node: Option<PathBuf>,
        tools: BTreeMap<String, PathBuf>,
        state: BundleState,
    ) -> HostContext {
        HostContext { node, tools, state }
    }

    /// The toolchain's Node.js.
    pub fn node(&self) -> Option<&Path> {
        self.node.as_deref()
    }

    /// The program or file called `name` in the `tools` of the `rolldown_plugin`.
    pub fn tool(&self, name: &str) -> Option<&Path> {
        self.tools.get(name).map(PathBuf::as_path)
    }
}

/// Changes how one library's own modules are built.
///
/// The host only ever passes files owned by the library the plugin is attached to, and runs it
/// the same way whether the library is compiled ahead of time or during the final link.
pub trait LibraryPlugin: Send + Sync {
    /// Whether `load` and `transform` depend only on the given file, with no cross-file state
    /// and no `collect` output, so incremental recompiles can rebuild only changed files.
    fn is_per_file(&self) -> bool {
        false
    }

    /// Globs of the files this plugin works on. A pattern set that matches none of the library's
    /// files fails the build. Leave empty for plugins that only provide virtual modules.
    fn files(&self) -> Vec<String> {
        Vec::new()
    }

    /// Claims `specifier` as a virtual module, returning its name.
    ///
    /// The host only asks about names in the `virtual_modules` of the `rolldown_plugin`.
    fn resolve(&self, _specifier: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// Provides TypeScript or JavaScript for a virtual module or a file matched by `files`.
    fn load(&self, _ctx: &HostContext, _path: &str) -> Result<Option<String>> {
        Ok(None)
    }

    fn transform(&self, _ctx: &HostContext, _module: &mut Module) -> Result<()> {
        Ok(())
    }

    /// Extracts data for the bundle plugin registered under the same name.
    fn collect(&self, _module: &Module) -> Result<Option<Value>> {
        Ok(None)
    }
}

/// Data returned by [`LibraryPlugin::collect`], in dependency order and then path order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collected(pub Vec<(String, Value)>);

/// Creates a library plugin from its options.
pub type LibraryFactory =
    Arc<dyn Fn(&Map<String, Value>) -> Result<Box<dyn LibraryPlugin>> + Send + Sync>;
/// Creates a bundle plugin from its options and the data its library side collected.
pub type BundleFactory = Arc<
    dyn Fn(&Map<String, Value>, Collected, HostContext) -> Result<Arc<dyn Pluginable>>
        + Send
        + Sync,
>;

/// Plugins linked into a runner, looked up by name.
#[derive(Clone, Default)]
pub struct Registry {
    /// Filled by [`Registry::library`], and read by the runner.
    #[doc(hidden)]
    pub library: BTreeMap<&'static str, LibraryFactory>,
    /// Filled by [`Registry::bundle`], and read by the runner.
    #[doc(hidden)]
    pub bundle: BTreeMap<&'static str, BundleFactory>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let names = (self.library.keys(), self.bundle.keys());
        formatter.debug_tuple("Registry").field(&names).finish()
    }
}

impl Registry {
    /// Registers a library plugin configured by deserializing its options.
    ///
    /// Fails if another library plugin has the same name.
    pub fn library<P: LibraryPlugin + DeserializeOwned + 'static>(
        &mut self,
        name: &'static str,
    ) -> Result<()> {
        let factory: LibraryFactory =
            Arc::new(|options| Ok(Box::new(parse_options::<P>(options)?)));
        let replaced = self.library.insert(name, factory);
        ensure!(replaced.is_none(), "two library plugins are registered as `{name}`");
        Ok(())
    }

    /// Registers a bundle plugin built from its options and the data its library side collected.
    ///
    /// Fails if another bundle plugin has the same name.
    pub fn bundle<O: DeserializeOwned + 'static, P: BundlePlugin>(
        &mut self,
        name: &'static str,
        create: fn(O, Collected, HostContext) -> P,
    ) -> Result<()> {
        let factory: BundleFactory = Arc::new(move |options, collected, context| {
            let state = context.state.clone();
            let plugin = create(parse_options(options)?, collected, context);
            Ok(Arc::new(Adapter { name, plugin, state }))
        });
        let replaced = self.bundle.insert(name, factory);
        ensure!(replaced.is_none(), "two bundle plugins are registered as `{name}`");
        Ok(())
    }
}

fn parse_options<T: DeserializeOwned>(options: &Map<String, Value>) -> Result<T> {
    serde_json::from_value(Value::Object(options.clone())).context("invalid options")
}
