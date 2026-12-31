//! Library plugins stay inside their library; bundle plugins only shape the output.

use rules_rolldown::manifest::Mode;
use rules_rolldown::plugin::rolldown::{
    HookAddonArgs, HookGenerateBundleArgs, HookInjectionOutputReturn, HookLoadArgs, HookLoadOutput,
    HookLoadReturn, HookNoopReturn, HookResolveIdArgs, HookResolveIdOutput, HookResolveIdReturn,
    HookUsage, PluginHookMeta, PluginOrder,
};
use rules_rolldown::plugin::{
    BundleContext, BundlePlugin, Collected, EmittedAsset, HostContext, LibraryPlugin, Module,
    Output, OutputAsset, Registry,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use test_support::{FORMS, Project, output};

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

    fn load(&self, _ctx: &HostContext, path: &str) -> anyhow::Result<Option<String>> {
        let code = "export const shout = (text: string): string => text + '!';";
        Ok((path == "shout.ts").then(|| code.into()))
    }

    fn transform(&self, _ctx: &HostContext, module: &mut Module) -> anyhow::Result<()> {
        module.code = module.code.replace("WORD", &self.replace);
        Ok(())
    }

    fn collect(&self, module: &Module) -> anyhow::Result<Option<Value>> {
        let message = module.code.split("t('").nth(1).and_then(|rest| rest.split('\'').next());
        Ok(message.map(|message| json!(message)))
    }
}

/// Serves collected messages as every virtual module it is asked for.
#[derive(Debug)]
struct MessageTable(String);

impl BundlePlugin for MessageTable {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &BundleContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok(Some(HookResolveIdOutput::from_id(format!("\0messages:{}", args.specifier))))
    }

    async fn load(&self, _ctx: &BundleContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        assert!(args.id.starts_with("\0messages:"), "asked to load {}", args.id);
        Ok(Some(HookLoadOutput { code: self.0.as_str().into(), ..Default::default() }))
    }
}

fn use_messages(files: &str, replace: &str) -> Value {
    json!({"name": "messages", "options": {"files": [files], "replace": replace}, "modes": ["development", "production"], "virtual_modules": ["virtual:*"]})
}

fn project() -> Project {
    let mut project = Project::new();
    project.registry.library::<Messages>("messages").unwrap();
    let table = |_, collected: Collected, _| {
        MessageTable(format!("export default {};", json!(collected.0)))
    };
    project.registry.bundle::<Value, _>("messages", table).unwrap();
    project
}

#[test]
fn library_plugin_changes_only_its_own_library() {
    // Arrange: two libraries containing the word, one with the plugin.
    let mut project = project()
        .library("//ui", &[("ui/ui.ts", "export const ui = 'WORD';")], json!({"name": "@app/ui"}))
        .library("//app", &[("app/main.ts", "import { ui } from '@app/ui';\nimport { shout } from 'virtual:shout';\nlog(shout(`WORD ${ui}`));")], json!({"deps": {"@app/ui": "//ui"}, "plugins": [use_messages("app/*.ts", "changed")]}));
    project.registry.library::<Messages>("other").unwrap();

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

    // Assert: the bundle saw the library's data.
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
    // Arrange: an npm package importing what the plugin provides, which only the app may import.
    let package = [
        ("package.json", r#"{"name": "pkg"}"#),
        ("index.js", "import value from 'virtual:messages';\nlog(String(value));"),
    ];
    let project = project()
        .package("pkg@1.0.0", &package, json!({}))
        .library(
            "//app",
            &[("app/main.ts", "import 'pkg';\nimport 'virtual:messages';")],
            json!({"deps": {"pkg": "pkg@1.0.0"}, "bundle_imports": ["virtual:messages"]}),
        )
        .bundle(json!({"plugins": [use_messages("", "")]}));

    // Act: link.
    let error = project.link_error();

    // Assert: the plugin, which answers everything it is asked, was not asked.
    assert!(error.contains("npm/pkg@1.0.0/index.js"), "{error}");
    assert!(error.contains("virtual:messages"), "{error}");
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
fn library_plugin_that_may_match_nothing_passes() {
    // Arrange: the same pattern, on a library that needs no files for it.
    let mut plugin = use_messages("**/*.svg", "");
    plugin["may_match_nothing"] = json!(true);
    let project = project().library(
        "//app",
        &[("app/main.ts", "log('main');")],
        json!({"plugins": [plugin]}),
    );

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the plugin changed nothing.
    assert_eq!(logs, ["main"]);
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

#[test]
fn bundle_plugin_cannot_answer_import_expected_by_another_library() {
    // Arrange: two libraries with the same import, which only the app lists in `bundle_imports`.
    let project = project()
        .library("//ui", &[("ui/ui.ts", "import 'virtual:messages';")], json!({"name": "@app/ui"}))
        .library(
            "//app",
            &[("app/main.ts", "import '@app/ui';\nimport 'virtual:messages';")],
            json!({"deps": {"@app/ui": "//ui"}, "bundle_imports": ["virtual:messages"]}),
        )
        .bundle(json!({"plugins": [use_messages("", "")]}));

    // Act: link.
    let error = project.link_error();

    // Assert: the other library is reported.
    assert!(error.contains("//ui: ui/ui.ts imports `virtual:messages`"), "{error}");
}

#[test]
fn bundle_plugin_cannot_answer_undeclared_virtual_module() {
    // Arrange: a library that expects a module, and a plugin that does not declare it.
    let mut plugin = use_messages("", "");
    plugin["virtual_modules"] = json!(["virtual:other"]);
    let project = project()
        .library(
            "//app",
            &[("app/main.ts", "import 'virtual:messages';")],
            json!({"bundle_imports": ["virtual:messages"]}),
        )
        .bundle(json!({"plugins": [plugin]}));

    // Act: link.
    let error = project.link_error();

    // Assert: the import stays unresolved.
    assert!(error.contains("virtual:messages"), "{error}");
}

#[test]
fn wildcard_bundle_import_keeps_importer_isolation() {
    // Arrange: a bundle plugin claiming `virtual:*`, with only `//app` declaring `virtual:msg/*`.
    let plugin = use_messages("", "");
    let allowed = project()
        .library(
            "//app",
            &[(
                "app/main.ts",
                "import messages from 'virtual:msg/one'; log(String(messages.length));",
            )],
            json!({"bundle_imports": ["virtual:msg/*"]}),
        )
        .bundle(json!({"plugins": [plugin.clone()]}));
    let blocked = project()
        .library(
            "//app",
            &[("app/main.ts", "import 'virtual:msg/one';")],
            json!({"bundle_imports": ["virtual:other/*"]}),
        )
        .bundle(json!({"plugins": [plugin]}));

    // Act: link both projects.
    let allowed_out = allowed.run(Mode::Production);
    let blocked_error = blocked.link_error();

    // Assert: only the library declaring the matching prefix can import it.
    assert_eq!(allowed_out, ["0"]);
    assert!(blocked_error.contains("virtual:msg/one"), "{blocked_error}");
}

#[test]
fn library_plugin_cannot_answer_undeclared_virtual_module() {
    // Arrange: an import that the plugin would answer if it were asked.
    let mut plugin = use_messages("**/*.ts", "");
    plugin["virtual_modules"] = json!([]);
    let project = project().library(
        "//app",
        &[("app/main.ts", "import { shout } from 'virtual:shout';\nlog(shout(``));")],
        json!({"plugins": [plugin]}),
    );

    // Act: link.
    let error = project.link_error();

    // Assert: the import stays unresolved.
    assert!(error.contains("`virtual:shout`, which none of its `deps` provide"), "{error}");
}

#[test]
fn library_plugins_cannot_provide_the_same_module() {
    // Arrange: two plugins that load different specifiers under one name.
    let [mut first, mut second] = [use_messages("**/*.ts", ""), use_messages("**/*.ts", "")];
    first["virtual_modules"] = json!(["virtual:shout"]);
    second["name"] = json!("other");
    second["virtual_modules"] = json!(["virtual:whisper"]);
    let code =
        "import * as a from 'virtual:shout';\nimport * as b from 'virtual:whisper';\nlog(a, b);";
    let mut project =
        project().library("//app", &[("app/main.ts", code)], json!({"plugins": [first, second]}));
    project.registry.library::<Whisper>("other").unwrap();

    // Act: link.
    let error = project.link_error();

    // Assert: both are named.
    assert!(error.contains("both provide `shout.ts`"), "{error}");
}

/// Provides `virtual:whisper` under the name that `Messages` uses.
#[derive(Deserialize)]
struct Whisper {}

impl LibraryPlugin for Whisper {
    fn resolve(&self, _specifier: &str) -> anyhow::Result<Option<String>> {
        Ok(Some("shout.ts".into()))
    }
}

/// Resolves every import to `id` and loads `code` for it.
#[derive(Debug, Deserialize)]
struct Redirect {
    id: String,
    code: Option<String>,
}

impl BundlePlugin for Redirect {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &BundleContext,
        _args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok(Some(HookResolveIdOutput::from_id(self.id.as_str())))
    }

    /// Asks to run before every other plugin, including the host.
    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        Some(PluginHookMeta { order: Some(PluginOrder::Pre) })
    }

    async fn load(&self, _ctx: &BundleContext, _args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let code = self.code.as_deref();
        Ok(code.map(|code| HookLoadOutput { code: code.into(), ..Default::default() }))
    }

    fn load_meta(&self) -> Option<PluginHookMeta> {
        self.resolve_id_meta()
    }
}

/// An app that imports `virtual:redirect`, and a file next to it that is in no library.
fn redirect(id: impl Fn(&Path) -> String, code: Option<&str>) -> Project {
    let mut project = Project::new().library(
        "//app",
        &[("app/main.ts", "import 'virtual:redirect';\nlog('main');"), ("app/other.ts", "")],
        json!({"bundle_imports": ["virtual:redirect"], "exports": {".": "app/main.ts"}}),
    );
    project.registry.bundle::<Redirect, _>("redirect", |redirect, _, _| redirect).unwrap();
    project.write(&[("secret.js", "log('secret');")]);
    let options = json!({"id": id(project.root()), "code": code});
    let plugin = json!({"name": "redirect", "options": options, "modes": ["production"], "virtual_modules": ["virtual:redirect"]});
    project.bundle(json!({"plugins": [plugin]}))
}

fn path_in(root: &Path, file: &str) -> String {
    root.join(file).to_string_lossy().into_owned()
}

#[test]
fn bundle_plugin_cannot_resolve_to_undeclared_file() {
    // Arrange: a virtual module whose id is a file that exists, left for others to load.
    let project = redirect(|root| path_in(root, "secret.js"), None);

    // Act: link.
    let error = project.link_error();

    // Assert: the file is not read.
    assert!(error.contains("Could not load secret.js"), "{error}");
    assert!(error.contains("plugin `redirect` threw an error"), "{error}");
}

#[test]
fn bundle_plugin_cannot_resolve_to_library_file() {
    // Arrange: a virtual module whose id belongs to a library.
    let project = redirect(|root| path_in(root, "app/other.ts"), Some(""));

    // Act: link.
    let error = project.link_error();

    // Assert: the plugin is reported.
    assert!(error.contains("which it does not own"), "{error}");
}

#[derive(Debug, Deserialize)]
struct ResolveOnly {
    id: String,
}

impl BundlePlugin for ResolveOnly {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
    }

    async fn resolve_id(
        &self,
        _ctx: &BundleContext,
        _args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok(Some(HookResolveIdOutput::from_id(self.id.as_str())))
    }

    fn resolve_id_meta(&self) -> Option<PluginHookMeta> {
        Some(PluginHookMeta { order: Some(PluginOrder::Pre) })
    }
}

#[test]
fn bundle_plugin_with_resolve_id_only_cannot_fall_through_to_disk() {
    // Arrange: a resolve_id-only bundle plugin pointing a virtual module at a file on disk.
    let mut project = Project::new().library(
        "//app",
        &[("app/main.ts", "import 'virtual:redirect';\nlog('main');")],
        json!({"bundle_imports": ["virtual:redirect"], "exports": {".": "app/main.ts"}}),
    );
    project.write(&[("secret.js", "log('secret');")]);
    project.registry.bundle::<ResolveOnly, _>("resolve_only", |plugin, _, _| plugin).unwrap();
    let plugin = json!({
        "name": "resolve_only",
        "options": {"id": path_in(project.root(), "secret.js")},
        "modes": ["production"],
        "virtual_modules": ["virtual:redirect"],
    });
    let project = project.bundle(json!({"plugins": [plugin]}));

    // Act: link.
    let error = project.link_error();

    // Assert: BundleScope still intercepts load and refuses to fall through to disk.
    assert!(error.contains("Could not load secret.js"), "{error}");
    assert!(error.contains("plugin `resolve_only` threw an error"), "{error}");
}

#[test]
fn bundle_plugin_module_cannot_import_undeclared_file() {
    // Arrange: a virtual module that imports a file by its path on disk.
    let mut project = redirect(|_| "\0redirect".into(), None);
    let code = format!("import {:?};", path_in(project.root(), "secret.js"));
    project.bundle["plugins"][0]["options"]["code"] = json!(code);

    // Act: link.
    let error = project.link_error();

    // Assert: resolution fails before touching the filesystem.
    assert!(error.contains("cannot resolve") && error.contains("secret.js"), "{error}");
}

#[test]
fn bundle_plugin_module_cannot_import_private_library_file() {
    // Arrange: a virtual module that imports a private library file by its path on disk.
    let mut project = redirect(|_| "\0redirect".into(), None);
    let code = format!("import {:?};", path_in(project.root(), "app/other.ts"));
    project.bundle["plugins"][0]["options"]["code"] = json!(code);

    // Act: link.
    let error = project.link_error();

    // Assert: filesystem fallback does not expose the private library file.
    assert!(error.contains("cannot resolve") && error.contains("app/other.ts"), "{error}");
}

/// Provides `virtual:target` for another bundle plugin's virtual module to import.
#[derive(Debug, Deserialize)]
struct TargetPlugin {}

impl BundlePlugin for TargetPlugin {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _ctx: &BundleContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        Ok((args.specifier == "virtual:target").then(|| HookResolveIdOutput::from_id("\0target")))
    }

    async fn load(&self, _ctx: &BundleContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        Ok((args.id == "\0target")
            .then(|| HookLoadOutput { code: "log('target');".into(), ..Default::default() }))
    }
}

#[test]
fn bundle_plugin_virtual_module_can_import_intentional_virtual_module() {
    // Arrange: a virtual module that imports another bundle plugin's virtual module.
    let mut project = redirect(|_| "\0redirect".into(), Some("import 'virtual:target';"));
    project.registry.bundle::<TargetPlugin, _>("target", |plugin, _, _| plugin).unwrap();
    let target = json!({"name": "target", "options": {}, "modes": ["production"], "virtual_modules": ["virtual:target"]});
    project.bundle["plugins"].as_array_mut().unwrap().push(target);

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: intentional virtual imports still resolve across bundle plugins.
    assert_eq!(logs, ["target", "main"]);
}

/// Calls `ctx.resolve(specifier, None)` from `generate_bundle` and asserts resolution fails.
#[derive(Debug, Deserialize)]
struct ProbeResolve {
    specifiers: Vec<String>,
}

impl BundlePlugin for ProbeResolve {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::GenerateBundle
    }

    async fn generate_bundle(
        &self,
        ctx: &BundleContext,
        _args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        for specifier in &self.specifiers {
            let error = ctx.resolve(specifier, None).await.unwrap_err();
            let message = format!("{error:#}");
            assert!(message.contains("cannot resolve"), "{specifier}: {message}");
        }
        Ok(())
    }
}

#[test]
fn bundle_context_resolve_without_importer_cannot_resolve_private_library_file() {
    // Arrange: a bundle plugin probing relative and absolute paths to a private library file.
    let mut project = Project::new().library(
        "//app",
        &[("app/main.ts", "log('main');"), ("app/other.ts", "export const secret = 1;")],
        json!({"exports": {".": "app/main.ts"}}),
    );
    project.registry.bundle::<ProbeResolve, _>("probe", |plugin, _, _| plugin).unwrap();
    let specifiers = vec!["./app/other".to_string(), path_in(project.root(), "app/other.ts")];
    let plugin =
        json!({"name": "probe", "options": {"specifiers": specifiers}, "modes": ["production"]});
    let project = project.bundle(json!({"plugins": [plugin]}));

    // Act: link (assertions run inside `generate_bundle`).
    let result = project.link(FORMS[0], Mode::Production);

    // Assert: neither lookup resolved the private file.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn library_unresolved_bundle_import_fails_before_filesystem_fallback() {
    // Arrange: a library declaring a `bundle_imports` path matching an existing file on disk with no
    // bundle plugin providing it.
    let project = Project::new().library(
        "//app",
        &[
            ("app/main.ts", "import 'app/other.ts';\nlog('main');"),
            ("app/other.ts", "log('private');"),
        ],
        json!({"bundle_imports": ["app/other.ts"], "exports": {".": "app/main.ts"}}),
    );

    // Act: link without a plugin answering `app/other.ts`.
    let error = project.link_error();

    // Assert: `DenyFallback` rejects the unresolved import instead of reading from disk.
    assert!(error.contains("cannot resolve") && error.contains("app/other.ts"), "{error}");
}

#[test]
fn bundle_plugin_ordered_first_leaves_library_code_alone() {
    // Arrange: a plugin that runs first and answers everything it is asked.
    let project = redirect(|_| "\0redirect".into(), Some("log('virtual');"));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: it only provided its own module.
    assert_eq!(logs, ["virtual", "main"]);
}

/// Puts `text` around chunks, and adds a file called `output` and one called `emitted`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Writer {
    text: String,
    is_last: bool,
    output: Option<String>,
    emitted: Option<String>,
}

impl BundlePlugin for Writer {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Banner | HookUsage::Footer | HookUsage::GenerateBundle
    }

    async fn banner(
        &self,
        _ctx: &BundleContext,
        _args: &HookAddonArgs,
    ) -> HookInjectionOutputReturn {
        Ok(Some(self.text.clone()))
    }

    async fn footer(
        &self,
        _ctx: &BundleContext,
        _args: &HookAddonArgs,
    ) -> HookInjectionOutputReturn {
        Ok(Some(self.text.clone()))
    }

    fn banner_meta(&self) -> Option<PluginHookMeta> {
        self.is_last.then_some(PluginHookMeta { order: Some(PluginOrder::Post) })
    }

    async fn generate_bundle(
        &self,
        ctx: &BundleContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        args.bundle.extend(self.output.iter().map(|name| {
            Output::Asset(Arc::new(OutputAsset {
                names: vec![],
                original_file_names: vec![],
                filename: name.as_str().into(),
                source: "".to_string().into(),
            }))
        }));
        if let Some(name) = &self.emitted {
            let source = "emitted".to_string().into();
            let file_name = Some(name.as_str().into());
            ctx.emit_file(EmittedAsset { file_name, source, ..Default::default() })?;
        }
        Ok(())
    }
}

/// An app with one `Writer` per element of `options`.
fn writers(options: &[Value]) -> Project {
    let names = ["first", "second"];
    let mut project =
        Project::new().library("//app", &[("app/main.ts", "log('main');")], json!({}));
    for name in names {
        project.registry.bundle::<Writer, _>(name, |writer, _, _| writer).unwrap();
    }
    let plugins: Vec<_> = names
        .iter()
        .zip(options)
        .map(|(name, options)| json!({"name": name, "options": options, "modes": ["production"]}))
        .collect();
    project.bundle(json!({"plugins": plugins}))
}

#[test]
fn bundle_plugin_hook_order_is_kept() {
    // Arrange: two banners, the first of which asks to run last.
    let project =
        writers(&[json!({"text": "// last", "is_last": true}), json!({"text": "// early"})]);

    // Act: link.
    let outputs = project.link(FORMS[0], Mode::Production).unwrap();

    // Assert: it did.
    let code = output(&outputs, "app.mjs");
    assert!(code.starts_with("// early\n// last\n"), "{code}");
}

#[test]
fn bundle_plugin_texts_survive_minifying() {
    // Arrange: comments that minifying would drop, on a minified bundle with a source map.
    let project = writers(&[json!({"text": "// first"}), json!({"text": "/* second */"})])
        .bundle(json!({"minify": true, "sourcemap": "file"}));

    // Act: link.
    let outputs = project.link(FORMS[0], Mode::Production).unwrap();

    // Assert: they are around the code, in the order of the plugins.
    let code = output(&outputs, "app.mjs");
    assert!(code.starts_with("// first\n/* second */\n"), "{code}");
    assert!(code.contains("\n// first\n/* second */\n//# sourceMappingURL"), "{code}");
}

#[test]
fn bundle_plugin_emitted_file_is_written() {
    // Arrange: a plugin that emits a file with a name of its own.
    let project = writers(&[json!({"emitted": "report.txt"})]);

    // Act: link.
    let outputs = project.link(FORMS[0], Mode::Production).unwrap();

    // Assert: it is there.
    assert_eq!(output(&outputs, "report.txt"), "emitted");
}

#[test]
fn bundle_plugins_cannot_emit_the_same_file() {
    // Arrange: two plugins that emit files with one name.
    let options = json!({"emitted": "report.txt"});
    let project = writers(&[options.clone(), options]);

    // Act: link.
    let error = project.link_error();

    // Assert: the second is reported, although Rolldown would drop it silently.
    assert!(error.contains("a file called `report.txt` was already emitted"), "{error}");
}

#[test]
fn bundle_plugin_cannot_emit_file_called_like_chunk() {
    // Arrange: a plugin that emits a file called like the entry.
    let project = writers(&[json!({"emitted": "app.mjs"})]);

    // Act: link.
    let error = project.link_error();

    // Assert: the name is reported.
    assert!(error.contains("two outputs are called app.mjs"), "{error}");
}

#[test]
fn bundle_plugin_cannot_replace_chunk() {
    // Arrange: a plugin that writes a file called like the entry.
    let project = writers(&[json!({"output": "app.mjs"})]);

    // Act: link.
    let error = project.link_error();

    // Assert: the name is reported.
    assert!(error.contains("two outputs are called app.mjs"), "{error}");
}

#[test]
fn bundle_plugins_cannot_write_the_same_file() {
    // Arrange: two plugins that write files with one name.
    let options = json!({"output": "report.txt"});
    let project = writers(&[options.clone(), options]);

    // Act: link.
    let error = project.link_error();

    // Assert: the name is reported.
    assert!(error.contains("two outputs are called report.txt"), "{error}");
}

#[test]
fn plugin_attached_twice_fails() {
    // Arrange: one plugin with two sets of options.
    let project = project().library(
        "//app",
        &[("app/main.ts", "log('WORD');")],
        json!({"plugins": [use_messages("**/*.ts", "a"), use_messages("**/*.ts", "b")]}),
    );

    // Act: link.
    let error = project.link_error();

    // Assert: the plugin is reported.
    assert!(error.contains("plugin `messages` is attached twice"), "{error}");
}

#[test]
fn registry_repeated_name_fails() {
    // Arrange: a registry with one plugin of each kind.
    let mut registry = Registry::default();
    registry.library::<Messages>("messages").unwrap();
    registry.bundle::<Writer, _>("messages", |writer, _, _| writer).unwrap();

    // Act: register others with the same name.
    let library = registry.library::<Whisper>("messages").unwrap_err();
    let bundle = registry.bundle::<Redirect, _>("messages", |redirect, _, _| redirect).unwrap_err();

    // Assert: neither replaces the first.
    assert_eq!(library.to_string(), "two library plugins are registered as `messages`");
    assert_eq!(bundle.to_string(), "two bundle plugins are registered as `messages`");
}

/// Replaces code with the paths of its programs.
#[derive(Deserialize)]
struct ShowPrograms {}

impl LibraryPlugin for ShowPrograms {
    fn files(&self) -> Vec<String> {
        vec!["**".into()]
    }

    fn transform(&self, ctx: &HostContext, module: &mut Module) -> anyhow::Result<()> {
        let paths = [ctx.node(), ctx.tool("sass"), ctx.tool("data"), ctx.tool("missing")];
        module.code = format!("log({:?});", format!("{paths:?}"));
        Ok(())
    }
}

/// An app whose plugin runs `sass`.
fn programs(sass: Value) -> Project {
    let tools = json!({"sass": sass, "data": "data.bin"});
    let plugin =
        json!({"name": "show", "modes": ["production"], "node": ["bin/node"], "tools": tools});
    let mut project =
        Project::new().library("//app", &[("app/main.ts", "")], json!({"plugins": [plugin]}));
    project.registry.library::<ShowPrograms>("show").unwrap();
    project
}

#[test]
fn library_plugin_context_has_node_and_tools() {
    // Arrange: a plugin with Node.js, a runnable tool, and a tool that is a file.
    let project = programs(json!(["bin/sass"]));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: it can find each by name.
    assert_eq!(logs, [r#"[Some("bin/node"), Some("bin/sass"), Some("data.bin"), None]"#]);
}

#[test]
fn tool_with_arguments_fails() {
    // Arrange: a tool whose command cannot be expressed as one path.
    let project = programs(json!(["python3", "sass.py"]));

    // Act: link.
    let error = project.link_error();

    // Assert: the tool is reported.
    assert!(error.contains("tool `sass` must be a program without arguments"), "{error}");
}

/// Optionally provides a virtual module and appends its `tag` to `'TRACE...'` markers.
#[derive(Deserialize)]
struct TracePlugin {
    files: Vec<String>,
    tag: String,
    #[serde(default)]
    provide: Option<(String, String)>,
}

impl LibraryPlugin for TracePlugin {
    fn files(&self) -> Vec<String> {
        self.files.clone()
    }

    fn resolve(&self, specifier: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .provide
            .as_ref()
            .filter(|(spec, _)| spec == specifier)
            .map(|(_, path)| path.clone()))
    }

    fn load(&self, _ctx: &HostContext, path: &str) -> anyhow::Result<Option<String>> {
        let code = "export const trace = 'TRACE';";
        Ok(self.provide.as_ref().filter(|(_, target)| target == path).map(|_| code.into()))
    }

    fn transform(&self, _ctx: &HostContext, module: &mut Module) -> anyhow::Result<()> {
        if let Some(end) = module
            .code
            .find("TRACE")
            .and_then(|start| module.code[start..].find('\'').map(|offset| start + offset))
        {
            module.code.insert_str(end, &format!(":{}", self.tag));
        }
        Ok(())
    }
}

fn trace_plugin(name: &str, files: &[&str], tag: &str, provide: Option<(&str, &str)>) -> Value {
    let virtual_modules: Vec<&str> = provide.iter().map(|(spec, _)| *spec).collect();
    json!({
        "name": name,
        "options": {"files": files, "tag": tag, "provide": provide},
        "modes": ["production"],
        "virtual_modules": virtual_modules,
        "may_match_nothing": true,
    })
}

fn trace_project(plugins: Vec<Value>) -> Project {
    let mut project = Project::new().library(
        "//app",
        &[("app/main.ts", "import { trace } from 'virtual:item';\nlog(trace);")],
        json!({"plugins": plugins}),
    );
    for name in ["first", "provider", "second", "skip"] {
        project.registry.library::<TracePlugin>(name).unwrap();
    }
    project
}

#[test]
fn virtual_module_runs_matching_other_plugins_in_order() {
    // Arrange: a provider with empty `files` between two plugins that match its virtual path.
    let project = trace_project(vec![
        trace_plugin("first", &["**/*.ts"], "first", None),
        trace_plugin("provider", &[], "provider", Some(("virtual:item", "app/item.ts"))),
        trace_plugin("second", &["app/*.ts"], "second", None),
    ]);

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: transforms ran in declared plugin order, including the `files = []` provider.
    assert_eq!(logs, ["TRACE:first:provider:second"]);
}

#[test]
fn virtual_module_skips_non_matching_other_plugins() {
    // Arrange: a provider alongside another plugin whose `files` globs do not match the module.
    let project = trace_project(vec![
        trace_plugin("provider", &[], "provider", Some(("virtual:item", "app/item.ts"))),
        trace_plugin("skip", &["other/*.ts"], "skip", None),
    ]);

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: only the provider transformed the virtual module.
    assert_eq!(logs, ["TRACE:provider"]);
}
