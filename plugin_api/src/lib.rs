//! What plugins are written against, without the runner that hosts them.
//!
//! Library plugins shape one library's modules, and bundle plugins shape the output.

use anyhow::{Context, Result};
use rolldown_plugin::Pluginable;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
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

/// Creates a library plugin from its options.
pub type LibraryFactory =
    Box<dyn Fn(&Map<String, Value>) -> Result<Box<dyn LibraryPlugin>> + Send + Sync>;
/// Creates a bundle plugin from its options and the data its library side collected.
pub type BundleFactory =
    Box<dyn Fn(&Map<String, Value>, Collected) -> Result<Arc<dyn Pluginable>> + Send + Sync>;

/// Plugins linked into a runner, looked up by name.
#[derive(Default)]
pub struct Registry {
    /// Filled by [`Registry::library`], and read by the runner.
    #[doc(hidden)]
    pub library: BTreeMap<&'static str, LibraryFactory>,
    /// Filled by [`Registry::bundle`], and read by the runner.
    #[doc(hidden)]
    pub bundle: BTreeMap<&'static str, BundleFactory>,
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
        let factory: BundleFactory = Box::new(move |options, collected| {
            Ok(Arc::new(create(parse_options(options)?, collected)))
        });
        self.bundle.insert(name, factory);
    }
}

fn parse_options<T: DeserializeOwned>(options: &Map<String, Value>) -> Result<T> {
    serde_json::from_value(Value::Object(options.clone())).context("invalid options")
}
