// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Real Rolldown + Oxc `transform` plugin performing AST-accurate scoped constant replacement.
//!
//! Uses `oxc_parser` and `oxc_ast_visit` so only true `IdentifierReference` expressions are
//! replaced — never TypeScript `declare const` bindings, string literals, comments, or object keys.

use oxc_allocator::Allocator;
use oxc_ast::ast::IdentifierReference;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::SourceType;
use rules_rolldown_plugin::{
    HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage, ModuleType, Plugin,
    SharedTransformPluginContext,
};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OxcDefinePlugin {
    /// Mode used for built-in `__DEV__` and `__MODE__` defines (`"dev"` or `"prod"`).
    pub mode: String,
    /// Additional compile-time replacements (`identifier -> replacement expression`).
    pub defines: BTreeMap<String, String>,
}

impl OxcDefinePlugin {
    pub fn new() -> Self {
        Self::default()
    }

    fn effective_mode(&self) -> &str {
        if self.mode.is_empty() {
            "prod"
        } else {
            self.mode.as_str()
        }
    }

    fn replacement_table(&self) -> BTreeMap<String, String> {
        let mode = self.effective_mode();
        let is_dev = if mode == "dev" { "true" } else { "false" };
        let mut table = BTreeMap::new();
        table.insert("__DEV__".to_string(), is_dev.to_string());
        table.insert("__MODE__".to_string(), format!("\"{mode}\""));
        for (k, v) in &self.defines {
            if !k.is_empty() {
                table.insert(k.clone(), v.clone());
            }
        }
        table
    }
}

struct IdentSpanCollector<'a> {
    table: &'a BTreeMap<String, String>,
    edits: Vec<(usize, usize, String)>,
}

impl<'a> Visit<'a> for IdentSpanCollector<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if let Some(replacement) = self.table.get(it.name.as_str()) {
            self.edits.push((
                it.span.start as usize,
                it.span.end as usize,
                replacement.clone(),
            ));
        }
        walk::walk_identifier_reference(self, it);
    }
}

fn source_type_for(id: &str, module_type: &ModuleType) -> Option<SourceType> {
    match module_type {
        ModuleType::Ts => Some(SourceType::ts()),
        ModuleType::Tsx => Some(SourceType::tsx()),
        ModuleType::Jsx => Some(SourceType::unambiguous().with_jsx(true)),
        ModuleType::Js => Some(SourceType::unambiguous()),
        _ => {
            let clean = id.split_once('?').map_or(id, |(p, _)| p);
            match Path::new(clean)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("ts" | "mts") => Some(SourceType::ts()),
                Some("tsx") => Some(SourceType::tsx()),
                Some("jsx") => Some(SourceType::unambiguous().with_jsx(true)),
                Some("js" | "mjs" | "cjs") => Some(SourceType::unambiguous()),
                _ => None,
            }
        }
    }
}

impl Plugin for OxcDefinePlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("oxc:define")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Transform
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if args.id.starts_with('\0') {
            return Ok(None);
        }
        let Some(source_type) = source_type_for(args.id, args.module_type) else {
            return Ok(None);
        };
        let table = self.replacement_table();
        if !table.keys().any(|k| args.code.contains(k.as_str())) {
            return Ok(None);
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, args.code, source_type).parse();
        if parsed.panicked || !parsed.diagnostics.is_empty() {
            return Ok(None);
        }
        let mut collector = IdentSpanCollector {
            table: &table,
            edits: Vec::new(),
        };
        collector.visit_program(&parsed.program);
        if collector.edits.is_empty() {
            return Ok(None);
        }
        collector.edits.sort_by_key(|b| std::cmp::Reverse(b.0));
        let mut out = args.code.to_string();
        for (start, end, replacement) in collector.edits {
            out.replace_range(start..end, &replacement);
        }
        Ok(Some(HookTransformOutput {
            code: Some(out),
            ..Default::default()
        }))
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;

    #[test]
    fn identSpanCollector_replacesExprOnlyAndPreservesDeclareConstAndStrings() {
        let src = "declare const __DEV__: boolean;\nconst label = \"__DEV__\";\nexport const isDev = __DEV__;\n";
        let plugin = OxcDefinePlugin {
            mode: "dev".into(),
            ..Default::default()
        };
        let table = plugin.replacement_table();
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, src, SourceType::ts()).parse();
        let mut collector = IdentSpanCollector {
            table: &table,
            edits: Vec::new(),
        };
        collector.visit_program(&parsed.program);

        assert_eq!(collector.edits.len(), 1);
        let (start, end, rep) = &collector.edits[0];
        let mut out = src.to_string();
        out.replace_range(*start..*end, rep);
        assert!(out.contains("declare const __DEV__: boolean;"));
        assert!(out.contains("const label = \"__DEV__\";"));
        assert!(out.contains("export const isDev = true;"));
    }
}
