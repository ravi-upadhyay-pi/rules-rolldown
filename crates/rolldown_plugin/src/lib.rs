//! Minimal `RolldownPlugin` trait and in-process plugin host.
//!
//! Designed to mirror Rolldown's lifecycle hooks so `oxc_plugin` targets can
//! be compiled together into a single runner binary per build graph.

use std::collections::BTreeSet;
use std::fmt;

#[derive(Debug, Clone)]
pub struct PluginError {
    pub plugin: String,
    pub message: String,
}

impl PluginError {
    pub fn new(plugin: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            plugin: plugin.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[plugin:{}] {}", self.plugin, self.message)
    }
}

impl std::error::Error for PluginError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveResult {
    pub id: String,
    pub external: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformOutput {
    pub code: String,
}

#[derive(Debug, Clone)]
pub struct BuildContext {
    pub target: String,
    pub mode: String,
    pub externals: BTreeSet<String>,
    pub notes: Vec<String>,
}

impl BuildContext {
    pub fn new(
        target: impl Into<String>,
        mode: impl Into<String>,
        externals: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            target: target.into(),
            mode: mode.into(),
            externals: externals.into_iter().collect(),
            notes: Vec::new(),
        }
    }

    pub fn is_external(&self, specifier: &str) -> bool {
        self.externals.iter().any(|ext| {
            specifier == ext || specifier.starts_with(&format!("{ext}/"))
        })
    }

    pub fn note(&mut self, msg: impl Into<String>) {
        self.notes.push(msg.into());
    }
}

/// Core trait implemented by `oxc_plugin` crates.
///
/// In the full integration this bridges directly to Rolldown's `Plugin` trait
/// and OXC's arena-allocated AST parser/transformer.
pub trait RolldownPlugin: Send + Sync {
    fn name(&self) -> &str;

    fn build_start(&self, _ctx: &mut BuildContext) -> Result<(), PluginError> {
        Ok(())
    }

    fn resolve_id(
        &self,
        _specifier: &str,
        _importer: Option<&str>,
        _ctx: &BuildContext,
    ) -> Result<Option<ResolveResult>, PluginError> {
        Ok(None)
    }

    fn load(&self, _id: &str, _ctx: &BuildContext) -> Result<Option<String>, PluginError> {
        Ok(None)
    }

    fn transform(
        &self,
        _id: &str,
        _code: &str,
        _ctx: &mut BuildContext,
    ) -> Result<Option<TransformOutput>, PluginError> {
        Ok(None)
    }

    fn render_chunk(
        &self,
        _chunk_name: &str,
        _code: &str,
        _ctx: &mut BuildContext,
    ) -> Result<Option<TransformOutput>, PluginError> {
        Ok(None)
    }

    fn build_end(&self, _ctx: &BuildContext) -> Result<(), PluginError> {
        Ok(())
    }
}

/// Synthesized in-process host owning every `RolldownPlugin` in one CLI binary.
#[derive(Default)]
pub struct PluginHost {
    plugins: Vec<Box<dyn RolldownPlugin>>,
}

impl PluginHost {
    pub fn new(plugins: Vec<Box<dyn RolldownPlugin>>) -> Self {
        Self { plugins }
    }

    pub fn names(&self) -> Vec<&str> {
        self.plugins.iter().map(|p| p.name()).collect()
    }

    pub fn build_start(&self, ctx: &mut BuildContext) -> Result<(), PluginError> {
        for plugin in &self.plugins {
            plugin.build_start(ctx)?;
        }
        Ok(())
    }

    pub fn resolve_id(
        &self,
        specifier: &str,
        importer: Option<&str>,
        ctx: &BuildContext,
    ) -> Result<ResolveResult, PluginError> {
        for plugin in &self.plugins {
            if let Some(resolved) = plugin.resolve_id(specifier, importer, ctx)? {
                return Ok(resolved);
            }
        }
        Ok(ResolveResult {
            id: specifier.to_string(),
            external: ctx.is_external(specifier),
        })
    }

    pub fn load(&self, id: &str, ctx: &BuildContext) -> Result<Option<String>, PluginError> {
        for plugin in &self.plugins {
            if let Some(code) = plugin.load(id, ctx)? {
                return Ok(Some(code));
            }
        }
        Ok(None)
    }

    pub fn transform(
        &self,
        id: &str,
        code: &str,
        ctx: &mut BuildContext,
    ) -> Result<String, PluginError> {
        let mut current = code.to_string();
        for plugin in &self.plugins {
            if let Some(output) = plugin.transform(id, &current, ctx)? {
                current = output.code;
            }
        }
        Ok(current)
    }

    pub fn render_chunk(
        &self,
        chunk_name: &str,
        code: &str,
        ctx: &mut BuildContext,
    ) -> Result<String, PluginError> {
        let mut current = code.to_string();
        for plugin in &self.plugins {
            if let Some(output) = plugin.render_chunk(chunk_name, &current, ctx)? {
                current = output.code;
            }
        }
        Ok(current)
    }

    pub fn build_end(&self, ctx: &BuildContext) -> Result<(), PluginError> {
        for plugin in &self.plugins {
            plugin.build_end(ctx)?;
        }
        Ok(())
    }
}
