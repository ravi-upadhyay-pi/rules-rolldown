// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Per-scope inline JSX pragma injection plugin (`ScopeJsxPlugin`).

use crate::scoped_plugin::lookup_by_short_path;
use anyhow::{bail, Result};
use rolldown_common::ModuleType;
use rolldown_plugin::{
    HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage, Plugin, PluginHookMeta,
    PluginOrder, SharedTransformPluginContext,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Per-scope JSX configuration lowered into an inline single-line pragma comment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeJsxConfig {
    /// `"react-jsx"`, `"react-jsxdev"`, `"react"`, `"classic"`, `"preserve"`, or empty.
    pub jsx: String,
    pub jsx_import_source: String,
    pub jsx_factory: String,
    pub jsx_fragment_factory: String,
}

impl ScopeJsxConfig {
    pub fn is_empty(&self) -> bool {
        self.jsx.is_empty()
            && self.jsx_import_source.is_empty()
            && self.jsx_factory.is_empty()
            && self.jsx_fragment_factory.is_empty()
    }

    pub fn to_inline_pragma(&self, scope_label: &str) -> Result<Option<String>> {
        validate_pragma_token(scope_label, "jsx_import_source", &self.jsx_import_source)?;
        validate_pragma_token(scope_label, "jsx_factory", &self.jsx_factory)?;
        validate_pragma_token(
            scope_label,
            "jsx_fragment_factory",
            &self.jsx_fragment_factory,
        )?;
        match self.jsx.as_str() {
            "" | "preserve" => Ok(None),
            "react-jsx" | "react-jsxdev" => {
                let source = if self.jsx_import_source.is_empty() {
                    "react"
                } else {
                    self.jsx_import_source.as_str()
                };
                Ok(Some(format!(
                    "/* @jsxRuntime automatic @jsxImportSource {source} */ "
                )))
            }
            "react" | "classic" => {
                let mut parts = vec!["@jsxRuntime classic".to_string()];
                if !self.jsx_factory.is_empty() {
                    parts.push(format!("@jsx {}", self.jsx_factory));
                }
                if !self.jsx_fragment_factory.is_empty() {
                    parts.push(format!("@jsxFrag {}", self.jsx_fragment_factory));
                }
                Ok(Some(format!("/* {} */ ", parts.join(" "))))
            }
            other => bail!(
                "{scope_label}: unsupported `jsx` mode '{other}' (expected 'react-jsx', 'react-jsxdev', 'react', 'classic', or 'preserve')"
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScopeJsxEntry {
    pub label: String,
    pub allowed_short_paths: FxHashSet<String>,
    pub config: ScopeJsxConfig,
}

#[derive(Debug)]
pub struct ScopeJsxPlugin {
    pragmas: Vec<String>,
    scope_by_short: FxHashMap<String, usize>,
    short_by_fs: Arc<FxHashMap<PathBuf, String>>,
}

impl ScopeJsxPlugin {
    pub fn new(
        entries: &[ScopeJsxEntry],
        short_by_fs: Arc<FxHashMap<PathBuf, String>>,
    ) -> Result<Self> {
        let mut pragmas = Vec::new();
        let mut scope_by_short = FxHashMap::default();
        for entry in entries {
            let Some(pragma) = entry.config.to_inline_pragma(&entry.label)? else {
                continue;
            };
            let idx = pragmas.len();
            pragmas.push(pragma);
            for sp in &entry.allowed_short_paths {
                scope_by_short.insert(sp.clone(), idx);
            }
        }
        Ok(Self {
            pragmas,
            scope_by_short,
            short_by_fs,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.pragmas.is_empty()
    }

    fn pragma_for_id(&self, id: &str) -> Option<&str> {
        lookup_by_short_path(id, &self.short_by_fs, &self.scope_by_short)
            .and_then(|&idx| self.pragmas.get(idx))
            .map(String::as_str)
    }
}

impl Plugin for ScopeJsxPlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("oxc:scope-jsx")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    fn transform_meta(&self) -> Option<PluginHookMeta> {
        Some(PluginHookMeta {
            order: Some(PluginOrder::Post),
        })
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if args.id.starts_with('\0') || !is_jsx_module(args.id, args.module_type) {
            return Ok(None);
        }
        let Some(pragma) = self.pragma_for_id(args.id) else {
            return Ok(None);
        };
        let transformed = prepend_inline_pragma(args.code, pragma);
        if transformed == args.code.as_str() {
            return Ok(None);
        }
        Ok(Some(HookTransformOutput {
            code: Some(transformed),
            ..Default::default()
        }))
    }
}

/// Inserts a single-line inline `pragma` with zero `\n` line shift, strictly after any UTF-8 BOM
/// and leading `#!...` shebang line.
pub fn prepend_inline_pragma(code: &str, pragma: &str) -> String {
    let bom_len = if code.starts_with('\u{FEFF}') {
        '\u{FEFF}'.len_utf8()
    } else {
        0
    };
    let after_bom = &code[bom_len..];
    if after_bom.starts_with("#!") {
        let Some(nl) = after_bom.find('\n') else {
            return code.to_string();
        };
        let insert_at = bom_len + nl + 1;
        let mut out = String::with_capacity(code.len() + pragma.len());
        out.push_str(&code[..insert_at]);
        out.push_str(pragma);
        out.push_str(&code[insert_at..]);
        return out;
    }
    let mut out = String::with_capacity(code.len() + pragma.len());
    out.push_str(&code[..bom_len]);
    out.push_str(pragma);
    out.push_str(after_bom);
    out
}

fn is_jsx_module(id: &str, module_type: &ModuleType) -> bool {
    if matches!(module_type, ModuleType::Jsx | ModuleType::Tsx) {
        return true;
    }
    let clean = id.split_once('?').map_or(id, |(p, _)| p);
    matches!(
        Path::new(clean)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("jsx" | "tsx")
    )
}

fn validate_pragma_token(scope_label: &str, field: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    if value.contains("*/") || value.chars().any(char::is_whitespace) {
        bail!(
            "{scope_label}: invalid `{field}` value '{value}': must not contain whitespace or `*/`"
        );
    }
    Ok(())
}
