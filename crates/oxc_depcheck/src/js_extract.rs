// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, CallExpression, ExportAllDeclaration, ExportFromDeclaration, Expression,
    ImportDeclaration, ImportExpression, JSXElement, JSXFragment, Statement,
    TSExternalModuleDeclaration, TSImportEqualsDeclaration, TSImportType, TSModuleReference,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// One extracted JS/TS module reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedImport {
    pub specifier: String,
    pub line: usize,
    /// True for `/// <reference path="..." />`, which resolves relative to the containing file even
    /// without a leading `./`.
    pub force_relative: bool,
}

/// Result of parsing and inspecting a single JS/TS/`.d.{ts,mts}` source file.
#[derive(Debug, Default)]
pub struct JsExtraction {
    pub imports: Vec<ExtractedImport>,
    pub errors: Vec<String>,
    pub has_jsx_syntax: bool,
    pub first_jsx_line: Option<usize>,
}

/// Returns true if `short_path` has a JSX-enabled extension (`.tsx` or `.jsx`).
pub fn has_jsx_extension(short_path: &str) -> bool {
    let lower = short_path.to_ascii_lowercase();
    lower.ends_with(".tsx") || lower.ends_with(".jsx")
}

/// Selects the `oxc_span::SourceType` for a JS/TS/`.d.{ts,mts}` path, or `None` for non-code files.
pub fn source_type_for_path(short_path: &str) -> Option<SourceType> {
    let lower = short_path.to_ascii_lowercase();
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts") {
        return Some(SourceType::d_ts());
    }
    if lower.ends_with(".tsx") {
        return Some(SourceType::tsx());
    }
    if lower.ends_with(".ts") || lower.ends_with(".mts") {
        return Some(SourceType::ts());
    }
    if lower.ends_with(".cts") {
        return Some(SourceType::ts().with_commonjs(true));
    }
    if lower.ends_with(".jsx") || lower.ends_with(".js") || lower.ends_with(".mjs") {
        return Some(SourceType::unambiguous().with_jsx(true));
    }
    if lower.ends_with(".cjs") {
        return Some(SourceType::cjs());
    }
    None
}

/// Parses `source` with `oxc_parser` and extracts imports, directives, JSX usage, and guard errors.
pub fn extract_js_ts(
    short_path: &str,
    source: &str,
    source_type: SourceType,
    is_ambient_dts: bool,
) -> JsExtraction {
    let mut out = JsExtraction::default();
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, source, source_type).parse();
    if ret.panicked || !ret.diagnostics.is_empty() {
        for diag in &ret.diagnostics {
            out.errors
                .push(format!("{short_path}: syntax error: {diag}"));
        }
        if out.errors.is_empty() {
            out.errors
                .push(format!("{short_path}: parser panicked on invalid syntax"));
        }
        return out;
    }
    let program = &ret.program;
    let first_stmt_start = program.body.first().map_or(source.len() as u32, stmt_start);
    let is_module_file = program.body.iter().any(is_top_level_module_stmt);
    if is_ambient_dts {
        for stmt in &program.body {
            if is_ambient_forbidden_top_level(stmt) {
                let line = line_of(source, stmt_start(stmt) as usize);
                out.errors.push(format!(
                    "{short_path}:{line}: ambient `.d.ts` targets forbid top-level `import`/`export` statements; use `rolldown_lib` for module `.d.ts` files"
                ));
            }
        }
    }
    scan_comments(
        short_path,
        source,
        &program.comments,
        first_stmt_start,
        is_ambient_dts,
        &mut out,
    );
    let mut visitor = AstExtractor {
        short_path,
        source,
        is_ambient_dts,
        is_module_file,
        out: &mut out,
    };
    visitor.visit_program(program);
    out
}

fn stmt_start(stmt: &Statement<'_>) -> u32 {
    use oxc_span::GetSpan;
    stmt.span().start
}

fn is_top_level_module_stmt(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::ImportDeclaration(_)
        | Statement::ExportDeclaration(_)
        | Statement::ExportNamedDeclaration(_)
        | Statement::ExportFromDeclaration(_)
        | Statement::ExportDefaultDeclaration(_)
        | Statement::ExportAllDeclaration(_)
        | Statement::TSExportAssignment(_)
        | Statement::TSNamespaceExportDeclaration(_) => true,
        Statement::TSImportEqualsDeclaration(decl) => {
            matches!(
                decl.module_reference,
                TSModuleReference::ExternalModuleReference(_)
            )
        }
        _ => false,
    }
}

fn is_ambient_forbidden_top_level(stmt: &Statement<'_>) -> bool {
    matches!(
        stmt,
        Statement::ImportDeclaration(_)
            | Statement::ExportDeclaration(_)
            | Statement::ExportNamedDeclaration(_)
            | Statement::ExportFromDeclaration(_)
            | Statement::ExportDefaultDeclaration(_)
            | Statement::ExportAllDeclaration(_)
            | Statement::TSExportAssignment(_)
            | Statement::TSNamespaceExportDeclaration(_)
            | Statement::TSImportEqualsDeclaration(_)
    )
}

fn scan_comments(
    short_path: &str,
    source: &str,
    comments: &[oxc_ast::Comment],
    first_stmt_start: u32,
    is_ambient_dts: bool,
    out: &mut JsExtraction,
) {
    for comment in comments {
        let start = comment.span.start as usize;
        let end = comment.span.end as usize;
        let raw = &source[start..end];
        if comment.is_line() && comment.span.end <= first_stmt_start {
            if let Some(ref_path) = parse_triple_slash_reference_path(raw) {
                out.imports.push(ExtractedImport {
                    specifier: ref_path,
                    line: line_of(source, start),
                    force_relative: true,
                });
            }
        }
        if !is_ambient_dts {
            let cs = comment.content_span();
            let content = &source[cs.start as usize..cs.end as usize];
            for (line_offset, pragma) in find_jsx_pragmas(content) {
                let line = line_of(source, cs.start as usize + line_offset);
                out.errors.push(format!(
                    "{short_path}:{line}: manual `{pragma}` pragma is disallowed in `rolldown_lib` targets; configure `jsx` via `tsconfig` or a plugin instead"
                ));
            }
        }
    }
}

fn parse_triple_slash_reference_path(raw_line_comment: &str) -> Option<String> {
    let rest = raw_line_comment.strip_prefix("///")?.trim();
    let lower = rest.to_ascii_lowercase();
    let after_ref = lower.strip_prefix("<reference")?;
    if !after_ref.starts_with(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    let body = rest["<reference".len()..].trim();
    let body = body
        .strip_suffix("/>")
        .or_else(|| body.strip_suffix('>'))?
        .trim();
    parse_xml_attr(body, "path")
}

fn parse_xml_attr(mut s: &str, attr_name: &str) -> Option<String> {
    while !s.is_empty() {
        s = s.trim_start();
        let eq = s.find('=')?;
        let name = s[..eq].trim();
        let after_eq = s[eq + 1..].trim_start();
        let quote = after_eq.as_bytes().first().copied()?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let rest = &after_eq[1..];
        let close = rest.find(quote as char)?;
        let value = &rest[..close];
        if name.eq_ignore_ascii_case(attr_name) {
            return Some(value.to_string());
        }
        s = &rest[close + 1..];
    }
    None
}

fn find_jsx_pragmas(content: &str) -> Vec<(usize, &'static str)> {
    const PRAGMAS: &[&str] = &["@jsxImportSource", "@jsxRuntime", "@jsxFrag", "@jsx"];
    let mut hits = Vec::new();
    let mut offset = 0;
    for raw_line in content.split('\n') {
        let stripped = raw_line.trim_start().trim_start_matches('*').trim_start();
        for &pragma in PRAGMAS {
            if let Some(after) = stripped.strip_prefix(pragma) {
                if after.is_empty() || after.starts_with(|c: char| c.is_ascii_whitespace()) {
                    hits.push((offset, pragma));
                    break;
                }
            }
        }
        offset += raw_line.len() + 1;
    }
    hits
}

struct AstExtractor<'s, 'o> {
    short_path: &'s str,
    source: &'s str,
    is_ambient_dts: bool,
    is_module_file: bool,
    out: &'o mut JsExtraction,
}

impl<'a> Visit<'a> for AstExtractor<'_, '_> {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.push_import(it.source.value.as_str(), it.span.start);
        walk::walk_import_declaration(self, it);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.push_import(it.source.value.as_str(), it.span.start);
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.push_import(it.source.value.as_str(), it.span.start);
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(ext) = &it.module_reference {
            self.push_import(ext.expression.value.as_str(), it.span.start);
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    fn visit_ts_import_type(&mut self, it: &TSImportType<'a>) {
        self.push_import(it.source.value.as_str(), it.span.start);
        walk::walk_ts_import_type(self, it);
    }

    fn visit_ts_external_module_declaration(&mut self, it: &TSExternalModuleDeclaration<'a>) {
        let name = it.id.value.as_str();
        if self.is_ambient_dts {
            let line = line_of(self.source, it.span.start as usize);
            self.out.errors.push(format!(
                "{}:{line}: ambient `.d.ts` targets forbid string-named `declare module '{name}'`",
                self.short_path
            ));
        } else if self.is_module_file {
            self.push_import(name, it.span.start);
        }
        walk::walk_ts_external_module_declaration(self, it);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Some(spec) = extract_expr_string(&it.source) {
            self.push_import(spec, it.span.start);
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if !it.optional && it.arguments.len() == 1 && is_ident(&it.callee, "require") {
            if let Some(spec) = extract_arg_string(&it.arguments[0]) {
                self.push_import(spec, it.span.start);
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        self.record_jsx(it.span.start);
        walk::walk_jsx_element(self, it);
    }

    fn visit_jsx_fragment(&mut self, it: &JSXFragment<'a>) {
        self.record_jsx(it.span.start);
        walk::walk_jsx_fragment(self, it);
    }
}

impl AstExtractor<'_, '_> {
    fn push_import(&mut self, spec: &str, start: u32) {
        self.out.imports.push(ExtractedImport {
            specifier: spec.to_string(),
            line: line_of(self.source, start as usize),
            force_relative: false,
        });
    }

    fn record_jsx(&mut self, start: u32) {
        self.out.has_jsx_syntax = true;
        if self.out.first_jsx_line.is_none() {
            self.out.first_jsx_line = Some(line_of(self.source, start as usize));
        }
    }
}

fn unwrap_expr<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    loop {
        match expr {
            Expression::ParenthesizedExpression(p) => expr = &p.expression,
            Expression::TSAsExpression(a) => expr = &a.expression,
            Expression::TSSatisfiesExpression(s) => expr = &s.expression,
            Expression::TSNonNullExpression(n) => expr = &n.expression,
            _ => return expr,
        }
    }
}

fn extract_expr_string<'a>(expr: &'a Expression<'a>) -> Option<&'a str> {
    match unwrap_expr(expr) {
        Expression::StringLiteral(s) => Some(s.value.as_str()),
        Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() && tpl.quasis.len() == 1 => {
            tpl.quasis[0].value.cooked.as_deref()
        }
        _ => None,
    }
}

fn extract_arg_string<'a>(arg: &'a Argument<'a>) -> Option<&'a str> {
    arg.as_expression().and_then(extract_expr_string)
}

fn is_ident(expr: &Expression<'_>, expected: &str) -> bool {
    matches!(unwrap_expr(expr), Expression::Identifier(id) if id.name == expected)
}

pub(crate) fn line_of(source: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(source.len());
    source[..clamped].bytes().filter(|&b| b == b'\n').count() + 1
}
