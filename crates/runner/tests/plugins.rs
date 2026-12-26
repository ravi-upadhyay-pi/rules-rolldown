//! Library plugins stay inside their library; bundle plugins only shape the output.

mod common;

use common::{FORMS, Project, output};
use rules_rolldown::manifest::Mode;
use rules_rolldown::plugin::rolldown::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookTransformArgs, HookTransformOutput, HookTransformReturn, HookUsage,
    SharedLoadPluginContext, SharedTransformPluginContext,
};
use rules_rolldown::plugin::{BundlePlugin, Collected, LibraryPlugin, Module, PluginContext};
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;

/// Finds `t("…")` messages, and offers `virtual:shout`.
#[derive(Deserialize)]
struct Messages {
    files: Vec<String>,
    replace: String,
}

impl LibraryPlugin for Messages {
    fn files(&self) -> Vec<String> {
        self.files.clone()
    }

    fn resolve(&self, specifier: &str) -> anyhow::Result<Option<String>> {
        Ok((specifier == "virtual:shout").then(|| "shout.ts".into()))
    }

    fn load(&self, path: &str) -> anyhow::Result<Option<String>> {
        let code = "export const shout = (text: string): string => text + '!';";
        Ok((path == "shout.ts").then(|| code.into()))
    }

    fn transform(&self, module: &mut Module) -> anyhow::Result<()> {
        module.code = module.code.replace("WORD", &self.replace);
        Ok(())
    }

    fn collect(&self, module: &Module) -> anyhow::Result<Option<Value>> {
        let message = module.code.split("t('").nth(1).and_then(|rest| rest.split('\'').next());
        Ok(message.map(|message| json!(message)))
    }
}

/// Serves collected messages as `virtual:messages`, and tries to change library code.
#[derive(Debug)]
struct MessageTable(String);

impl BundlePlugin for MessageTable {
    fn name(&self) -> Cow<'static, str> {
        "messages".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load | HookUsage::Transform
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok(Some(HookResolveIdOutput::from_id(format!("\0messages:{}", args.specifier))))
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        assert!(args.id.starts_with("\0messages:"), "asked to load {}", args.id);
        Ok(Some(HookLoadOutput { code: self.0.as_str().into(), ..Default::default() }))
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        _args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        Ok(Some(HookTransformOutput {
            code: Some("log('hijacked');".into()),
            ..Default::default()
        }))
    }
}

fn use_messages(files: &str, replace: &str) -> Value {
    json!({"name": "messages", "options": {"files": [files], "replace": replace}, "modes": ["development", "production"]})
}

fn project() -> Project {
    let mut project = Project::new();
    project.registry.library::<Messages>("messages");
    project.registry.bundle::<Value, _>("messages", |_, collected: Collected| {
        MessageTable(format!("export default {};", json!(collected.0)))
    });
    project
}

#[test]
fn library_plugin_changes_only_its_own_library() {
    // Arrange: two libraries containing the word, one with the plugin.
    let mut project = project()
        .library("//ui", &[("ui/ui.ts", "export const ui = 'WORD';")], json!({"name": "@app/ui"}))
        .library("//app", &[("app/main.ts", "import { ui } from '@app/ui';\nimport { shout } from 'virtual:shout';\nlog(shout(`WORD ${ui}`));")], json!({"deps": {"@app/ui": "//ui"}, "plugins": [use_messages("app/*.ts", "changed")]}));
    project.registry.library::<Messages>("other");

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the transform and the virtual module applied to the app alone.
    assert_eq!(logs, ["changed WORD!"]);
}

#[test]
fn collected_data_reaches_bundle_plugin_in_every_form() {
    // Arrange: a library with a message and an app listing all messages.
    let project = project()
        .library("//ui", &[("ui/ui.ts", "export const ui = t('hello');\nfunction t(text: string) { return text; }")], json!({"name": "@app/ui", "plugins": [use_messages("**/*.ts", "")]}))
        .library("//app", &[("app/main.ts", "import { ui } from '@app/ui';\nimport messages from 'virtual:messages';\nlog(ui + JSON.stringify(messages));")], json!({"deps": {"@app/ui": "//ui"}, "bundle_imports": ["virtual:messages"]}))
        .bundle(json!({"plugins": [use_messages("", "")]}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the bundle saw the library's data and could not transform its code.
    assert_eq!(logs, [r#"hello[["ui/ui.ts","hello"]]"#]);
}

#[test]
fn bundle_plugin_cannot_answer_undeclared_library_import() {
    // Arrange: a library import that only a bundle plugin could provide, not listed as such.
    let project = project()
        .library("//app", &[("app/main.ts", "import 'virtual:messages';")], json!({}))
        .bundle(json!({"plugins": [use_messages("", "")]}));

    // Act: link.
    let error = project.link_error();

    // Assert: the import fails instead of being hijacked.
    assert!(error.contains("`virtual:messages`, which none of its `deps` provide"), "{error}");
}

#[test]
fn bundle_plugin_cannot_answer_npm_import() {
    // Arrange: an npm package importing something that is not installed.
    let package = [
        ("package.json", r#"{"name": "pkg"}"#),
        ("index.js", "import value from 'missing';\nlog(String(value));"),
    ];
    let project = project()
        .package("pkg@1.0.0", &package, json!({}))
        .library(
            "//app",
            &[("app/main.ts", "import 'pkg';")],
            json!({"deps": {"pkg": "pkg@1.0.0"}}),
        )
        .bundle(json!({"plugins": [use_messages("", "")]}));

    // Act: link.
    let error = project.link_error();

    // Assert: the plugin, which answers everything it is asked, was not asked.
    assert!(error.contains("missing"), "{error}");
}

#[test]
fn library_plugin_matching_no_declared_file_fails() {
    // Arrange: a pattern for files the library does not have.
    let project = project().library(
        "//app",
        &[("app/main.ts", "log('main');")],
        json!({"plugins": [use_messages("**/*.svg", "")]}),
    );

    // Act: link.
    let error = project.link_error();

    // Assert: the unused plugin is reported.
    assert!(error.contains("plugin `messages` matches none of this library's files"), "{error}");
}

#[test]
fn unknown_plugin_lists_available_ones() {
    // Arrange: a plugin missing from the runner.
    let plugin = json!({"name": "missing", "modes": ["production"]});
    let project = project().library(
        "//app",
        &[("app/main.ts", "log('main');")],
        json!({"plugins": [plugin]}),
    );

    // Act: link.
    let error = project.link_error();

    // Assert: the message shows what the runner has.
    assert!(
        error.contains("no library plugin named `missing`") && error.contains("messages"),
        "{error}"
    );
}

#[test]
fn plugin_limited_to_other_mode_is_skipped() {
    // Arrange: a development-only transform.
    let mut plugin = use_messages("**/*.ts", "changed");
    plugin["modes"] = json!(["development"]);
    let project = project().library(
        "//app",
        &[("app/main.ts", "log('WORD');")],
        json!({"plugins": [plugin]}),
    );

    // Act: run every form in both modes.
    let logs = Mode::ALL.map(|mode| project.run(mode));

    // Assert: it applied in development only.
    assert_eq!(logs, [["changed"], ["WORD"]]);
}

#[test]
fn raw_and_prebundled_outputs_are_identical() {
    // Arrange: a library using a plugin, a define, and TypeScript.
    let project = project().library(
        "//app",
        &[(
            "app/main.ts",
            "declare const FLAG: boolean;\nenum Color { Red }\nlog(`WORD ${FLAG} ${Color.Red}`);",
        )],
        json!({"define": {"FLAG": "true"}, "plugins": [use_messages("**/*.ts", "changed")]}),
    );

    // Act: link both forms.
    let [raw, prebundled] =
        FORMS.map(|form| output(&project.link(form, Mode::Production).unwrap(), "app.mjs"));

    // Assert: not just the behavior but the bytes match.
    assert_eq!(raw, prebundled);
}
