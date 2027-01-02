//! Two plugins for `t("…")` calls: `messages` gathers them from libraries and provides them to the
//! bundle as `virtual:messages`, and `translate` writes translations over them.

use anyhow::{Context as _, Result, bail};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Argument, CallExpression, Expression};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};
use rolldown_plugin_api::rolldown::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage,
};
use rolldown_plugin_api::{
    BundleContext, BundlePlugin, Collected, HostContext, LibraryPlugin, Module, Registry,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

pub fn register(registry: &mut Registry) -> Result<()> {
    registry.library::<FindMessages>("messages")?;
    registry
        .bundle::<Map<String, Value>, _>("messages", |_, collected, _| Messages::new(collected))?;
    registry.library::<Translate>("translate")
}

/// Library side of `messages`: collects `t("...")` calls for the bundle.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindMessages {}

impl LibraryPlugin for FindMessages {
    fn files(&self) -> Vec<String> {
        vec!["**/*.tsx".into()]
    }

    fn collect(&self, module: &Module) -> Result<Option<Value>> {
        let messages: Vec<_> =
            find_t_calls(&module.path, &module.code)?.into_iter().map(|(_, text)| text).collect();
        Ok((!messages.is_empty()).then(|| json!(messages)))
    }
}

/// Replaces `t("...")` calls with their translations.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Translate {
    /// JSON file of message to translation, from the plugin's `default_inputs`.
    translations: PathBuf,
}

impl LibraryPlugin for Translate {
    fn files(&self) -> Vec<String> {
        vec!["**/*.tsx".into()]
    }

    fn transform(&self, _ctx: &HostContext, module: &mut Module) -> Result<()> {
        let file = &self.translations;
        let raw =
            fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let translations: BTreeMap<String, String> =
            serde_json::from_str(&raw).with_context(|| format!("parsing {}", file.display()))?;
        let mut calls = find_t_calls(&module.path, &module.code)?;
        calls.sort_by_key(|(span, _)| span.start);
        for (span, message) in calls.into_iter().rev() {
            if let Some(translation) = translations.get(&message) {
                module.code.replace_range(
                    span.start as usize..span.end as usize,
                    &serde_json::to_string(translation)?,
                );
            }
        }
        Ok(())
    }
}

/// Finds every direct `t("...")` call expression and its byte span using `oxc_parser`.
fn find_t_calls(path: &str, code: &str) -> Result<Vec<(Span, String)>> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_else(|_| SourceType::tsx());
    let parsed = Parser::new(&allocator, code, source_type).parse();
    if parsed.panicked || !parsed.diagnostics.is_empty() {
        let errors: Vec<_> = parsed.diagnostics.iter().map(ToString::to_string).collect();
        bail!("parsing {path}: {}", errors.join("; "));
    }
    let mut visitor = CallFinder::default();
    visitor.visit_program(&parsed.program);
    Ok(visitor.0)
}

#[derive(Default)]
struct CallFinder(Vec<(Span, String)>);

impl<'a> Visit<'a> for CallFinder {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !call.optional
            && call.type_arguments.is_none()
            && let Expression::Identifier(callee) = &call.callee
            && callee.name == "t"
            && let [Argument::StringLiteral(literal)] = call.arguments.as_slice()
        {
            self.0.push((call.span, literal.value.to_string()));
        }
        walk::walk_call_expression(self, call);
    }
}

/// A stand-in for real translations: every message in capitals.
#[derive(Debug)]
struct Messages(Map<String, Value>);

impl Messages {
    fn new(collected: Collected) -> Messages {
        let messages = collected.0.iter().flat_map(|(_, found)| found.as_array()).flatten();
        let messages = messages.filter_map(Value::as_str);
        Messages(messages.map(|text| (text.into(), json!(text.to_uppercase()))).collect())
    }
}

const ID: &str = "\0messages";

impl BundlePlugin for Messages {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &BundleContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok((args.specifier == "virtual:messages").then(|| HookResolveIdOutput::from_id(ID)))
    }

    async fn load(&self, _ctx: &BundleContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        Ok((args.id == ID).then(|| HookLoadOutput {
            code: format!("export default {};", json!(self.0)).into(),
            ..Default::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::process;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempJson(PathBuf);

    impl TempJson {
        fn new(content: &str) -> TempJson {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path =
                env::temp_dir().join(format!("messages_plugin_test_{}_{}.json", process::id(), id));
            fs::write(&path, content).unwrap();
            TempJson(path)
        }
    }

    impl Drop for TempJson {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn module(code: &str) -> Module {
        Module { path: "ui/sample.tsx".into(), code: code.into() }
    }

    #[test]
    fn transform_jsx_apostrophe_rewrites_following_call() {
        // Arrange: JSX text containing an unescaped apostrophe before a `t("Hello")` expression.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target =
            module(r#"export const view = <><p>Don't touch</p><p>{t("Hello")}</p></>;"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: the apostrophe in JSX text does not hide the following `t("Hello")` call.
        assert_eq!(target.code, r#"export const view = <><p>Don't touch</p><p>{"Hola"}</p></>;"#);
    }

    #[test]
    fn transform_regex_literals_are_preserved() {
        // Arrange: regex literals containing `t("Hello")` and a bare quote before a real call.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(
            r#"const re = /t("Hello")/;
const quote = /'/;
const msg = t("Hello");"#,
        );

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: regex literals stay intact and the real call is translated.
        assert_eq!(
            target.code,
            r#"const re = /t("Hello")/;
const quote = /'/;
const msg = "Hola";"#,
        );
    }

    #[test]
    fn transform_identifier_suffix_preserves_call() {
        // Arrange: source with `greet("Hello")` alongside standalone `t("Hello")`.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = greet("Hello") + t("Hello");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: `greet("Hello")` is untouched and standalone `t("Hello")` is rewritten.
        assert_eq!(target.code, r#"const x = greet("Hello") + "Hola";"#);
    }

    #[test]
    fn transform_member_call_with_whitespace_preserves_call() {
        // Arrange: member calls with whitespace after `.` and optional chaining alongside `t("Hello")`.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = obj. t("Hello") + obj?.t("Hello") + t("Hello");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: member accesses are preserved while the direct call is replaced.
        assert_eq!(target.code, r#"const x = obj. t("Hello") + obj?.t("Hello") + "Hola";"#);
    }

    #[test]
    fn transform_replacement_containing_call_does_not_cascade() {
        // Arrange: translations where the replacement of "A" itself contains `t("B")`.
        let file = TempJson::new(r#"{"A": "t(\"B\")", "B": "C"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = t("A");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: the emitted string literal is not re-scanned for `"B"`.
        assert_eq!(target.code, r#"const x = "t(\"B\")";"#);
    }

    #[test]
    fn transform_js_string_escapes_are_decoded() {
        // Arrange: calls using JS-only string escapes (`\'` and `\x48`).
        let file = TempJson::new(r#"{"It's": "Es", "Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = t("It\'s") + t("\x48ello");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: decoded string literals match the translation keys.
        assert_eq!(target.code, r#"const x = "Es" + "Hola";"#);
    }

    #[test]
    fn transform_comments_and_strings_are_preserved() {
        // Arrange: `t("Hello")` inside comments, strings, template text, and `${...}`.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(
            r#"// t("Hello")
/* t("Hello") */
const a = "t(\"Hello\")";
const b = 't("Hello")';
const c = `t("Hello") ${t("Hello")}`;"#,
        );

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: only the live call inside `${...}` is replaced.
        assert_eq!(
            target.code,
            r#"// t("Hello")
/* t("Hello") */
const a = "t(\"Hello\")";
const b = 't("Hello")';
const c = `t("Hello") ${"Hola"}`;"#,
        );
    }

    #[test]
    fn transform_non_string_translation_value_fails() {
        // Arrange: a translations file whose value is a number rather than a string.
        let file = TempJson::new(r#"{"Hello": 42}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = t("Hello");"#);

        // Act: transform the module.
        let error = plugin.transform(&HostContext::default(), &mut target).unwrap_err();

        // Assert: parsing fails with the file path in context.
        let message = format!("{error:#}");
        assert!(message.contains(&format!("parsing {}", file.0.display())), "{message}");
    }

    #[test]
    fn deserialize_unknown_option_fails() {
        // Arrange: plugin options containing an unexpected key.
        let options = json!({"translations": "spanish.json", "unexpected": true});

        // Act: deserialize `Translate`.
        let result = serde_json::from_value::<Translate>(options);

        // Assert: unknown fields are rejected.
        assert!(result.is_err());
    }

    #[test]
    fn collect_t_calls_returns_messages() {
        // Arrange: source with one call.
        let target = module(r#"const x = t("Hello");"#);

        // Act: collect its messages.
        let collected = FindMessages {}.collect(&target).unwrap();

        // Assert: the bundle side receives the message.
        assert_eq!(collected, Some(json!(["Hello"])));
    }

    #[test]
    fn transform_generic_call_is_preserved() {
        // Arrange: a generic `t<string>("Hello")` call alongside a plain `t("Hello")` call.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = t<string>("Hello") + t("Hello");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: the generic call is untouched while the plain call is translated.
        assert_eq!(target.code, r#"const x = t<string>("Hello") + "Hola";"#);
    }

    #[test]
    fn transform_optional_call_is_preserved() {
        // Arrange: an optional call `t?.("Hello")` alongside a plain `t("Hello")` call.
        let file = TempJson::new(r#"{"Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = t?.("Hello") + t("Hello");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: the optional call is untouched while the plain call is translated.
        assert_eq!(target.code, r#"const x = t?.("Hello") + "Hola";"#);
    }

    #[test]
    fn transform_call_inside_type_arguments_rewrites_inner_without_overlapping() {
        // Arrange: a nested `t("A")` inside a generic `t<...>("Hello")` call's type arguments.
        let file = TempJson::new(r#"{"A": "", "Hello": "Hola"}"#);
        let plugin = Translate { translations: file.0.clone() };
        let mut target = module(r#"const x = t<{ [t("A")]: 1 }>("Hello");"#);

        // Act: transform the module.
        plugin.transform(&HostContext::default(), &mut target).unwrap();

        // Assert: only the inner non-generic `t("A")` is rewritten with no overlapping span panic.
        assert_eq!(target.code, r#"const x = t<{ [""]: 1 }>("Hello");"#);
    }
}
