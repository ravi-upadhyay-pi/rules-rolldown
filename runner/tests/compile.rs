//! Compiler options and the JavaScript they produce.

use anyhow::Result;
use rules_rolldown::compile::{Content, compile_code};
use rules_rolldown::manifest::{Mode, Platform};
use rules_rolldown::plugin::Module;
use rules_rolldown::tsconfig::{EmitOptions, Jsx};
use serde_json::json;
use std::collections::BTreeMap;
use test_support::{FORMS, Form, Project, execute, output};

const PREACT: &str =
    "import { h, Fragment } from 'preact';\nexport const view: unknown = <><b title=\"hi\" /></>;";

fn compile(tsconfig: EmitOptions, code: &str) -> Result<String> {
    let module = Module { path: "app/main.tsx".into(), code: code.into() };
    match compile_code(&tsconfig, &BTreeMap::new(), Mode::Production, module, false)?.content {
        Content::Text(code, _) => Ok(code),
        Content::File(file) => panic!("compiled code is in {}", file.display()),
    }
}

fn preact(jsx: Jsx) -> EmitOptions {
    EmitOptions {
        jsx,
        jsx_factory: Some("h".into()),
        jsx_fragment_factory: Some("Fragment".into()),
        ..Default::default()
    }
}

#[test]
fn compile_code_jsx_factory_keeps_its_import() {
    // Arrange: a module whose imports are only used by JSX.
    let options = preact(Jsx::React);

    // Act: compile it.
    let code = compile(options, PREACT).unwrap();

    // Assert: the imports are still there for the calls.
    assert!(code.contains("import { h, Fragment } from \"preact\""), "{code}");
    assert!(code.contains("h(Fragment, null") && code.contains("h(\"b\""), "{code}");
}

#[test]
fn compile_code_jsx_preserve_keeps_elements() {
    // Arrange: the same module, with its JSX left for another tool.
    let options = preact(Jsx::Preserve);

    // Act: compile it.
    let code = compile(options, PREACT).unwrap();

    // Assert: types are gone, but JSX and its imports are not.
    assert!(code.contains("import { h, Fragment } from \"preact\""), "{code}");
    assert!(code.contains("view = <><b title=\"hi\" /></>"), "{code}");
}

#[test]
fn compile_code_jsx_runtime_follows_jsx() {
    // Arrange: both forms of the automatic runtime, imported from another package.
    let options = [Jsx::ReactJsx, Jsx::ReactJsxdev].map(|jsx| EmitOptions {
        jsx,
        jsx_import_source: Some("preact".into()),
        ..Default::default()
    });

    // Act: compile an element with each in production mode.
    let [stock, dev] =
        options.map(|options| compile(options, "export const view = <b />;").unwrap());

    // Assert: `react-jsxdev` uses the development runtime anyway.
    assert!(stock.contains("\"preact/jsx-runtime\""), "{stock}");
    assert!(dev.contains("\"preact/jsx-dev-runtime\""), "{dev}");
}

#[test]
fn compile_code_verbatim_module_syntax_keeps_unused_imports() {
    // Arrange: an import that nothing uses.
    let code = "import { unused } from './unused';\nexport {};";
    let verbatim = EmitOptions { verbatim_module_syntax: true, ..Default::default() };

    // Act: compile it with and without the option.
    let [default, verbatim] =
        [EmitOptions::default(), verbatim].map(|options| compile(options, code).unwrap());

    // Assert: only the option keeps it.
    assert!(!default.contains("./unused"), "{default}");
    assert!(verbatim.contains("./unused"), "{verbatim}");
}

#[test]
fn compile_code_target_lowers_syntax() {
    // Arrange: a module using syntax from ES2020.
    let code = "export const name = (user) => user?.name;";
    let old = EmitOptions { target: Some("es2019".into()), ..Default::default() };

    // Act: compile it with and without an older target.
    let [default, old] =
        [EmitOptions::default(), old].map(|options| compile(options, code).unwrap());

    // Assert: only the target lowers it.
    assert!(default.contains("?."), "{default}");
    assert!(!old.contains("?."), "{old}");
}

#[test]
fn compile_code_unknown_target_fails() {
    // Arrange: a target that no edition has.
    let options = EmitOptions { target: Some("es1".into()), ..Default::default() };

    // Act: compile with it.
    let error = compile(options, "export {};").unwrap_err();

    // Assert: the option is named.
    assert!(error.to_string().contains("invalid `target`"), "{error}");
}

#[test]
fn compile_code_decorator_metadata_records_types() {
    // Arrange: a decorated property of a nullable type.
    let code = "declare const column: PropertyDecorator;\nexport class User { @column name!: string | null; }";
    let options = |strict| EmitOptions {
        experimental_decorators: true,
        emit_decorator_metadata: true,
        strict: Some(strict),
        ..Default::default()
    };

    // Act: compile it with and without strict null checks.
    let [strict, loose] = [true, false].map(|strict| compile(options(strict), code).unwrap());

    // Assert: `null` only counts as part of the type when checking is strict.
    assert!(strict.contains("\"design:type\", Object"), "{strict}");
    assert!(loose.contains("\"design:type\", String"), "{loose}");
}

#[test]
fn link_class_fields_follow_use_define() {
    // Arrange: a field that hides a setter of its base class, or calls it when assigned.
    let code = "class Base { set size(value: number) { log(`set ${value}`); } }\nclass Box extends Base { size = 1; label?: string; }\nlog(Object.keys(new Box()).join());";
    let project = |tsconfig| {
        Project::new()
            .library("//app", &[("app/main.ts", code)], json!({"tsconfig": tsconfig}))
            .run(Mode::Production)
    };

    // Act: run it by default, with the option off, and with a target that turns it off.
    let define = project(json!({}));
    let assign = project(json!({"use_define_for_class_fields": false}));
    let old = project(json!({"target": "es2021"}));

    // Assert: fields are defined unless the option or target says otherwise.
    assert_eq!(define, ["size,label"]);
    assert_eq!(assign, ["set 1", ""]);
    assert_eq!(old, assign);
}

#[test]
fn link_jsx_preserve_reaches_output() {
    // Arrange: a library that leaves its JSX for another tool.
    let project = Project::new().library(
        "//app",
        &[("app/main.tsx", "const b = 'b';\nlog(<b title={b} />);")],
        json!({"tsconfig": {"jsx": "preserve"}}),
    );

    // Act: link both forms.
    let [raw, prebundled] =
        FORMS.map(|form| output(&project.link(form, Mode::Production).unwrap(), "app.mjs"));

    // Assert: the bundle still contains the element.
    assert_eq!(raw, prebundled);
    assert!(raw.contains("<b title="), "{raw}");
}

#[test]
fn link_neutral_library_runs_on_every_platform() {
    // Arrange: a library for any runtime, and one for browsers.
    let project = |library: &str, bundle: &str| {
        Project::new()
            .library("//app", &[("app/main.ts", "log('main');")], json!({"platforms": [library]}))
            .bundle(json!({"platform": bundle}))
    };

    // Act: link the first for each platform, and the second for any runtime.
    let logs = ["browser", "node", "neutral"].map(|bundle| {
        execute(&project("neutral", bundle).link(Form::Raw, Mode::Production).unwrap(), "app")
    });
    let error = project("browser", "neutral").link_error();

    // Assert: only the browser library is refused.
    assert_eq!(logs, [["main"], ["main"], ["main"]]);
    assert!(
        error.contains(&format!("does not support platform {:?}", Platform::Neutral)),
        "{error}"
    );
}

#[test]
fn compile_again_per_file_plugin_recompiles_only_changed_file() {
    // Arrange: a library with two files and a per-file plugin that counts transforms.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    #[derive(serde::Deserialize)]
    struct PerFile {}
    impl rules_rolldown::plugin::LibraryPlugin for PerFile {
        fn is_per_file(&self) -> bool {
            true
        }
        fn files(&self) -> Vec<String> {
            vec!["**/*.ts".into()]
        }
        fn transform(
            &self,
            _ctx: &rules_rolldown::plugin::HostContext,
            _module: &mut Module,
        ) -> Result<()> {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }
    let mut project = Project::new().library(
        "//app",
        &[("app/a.ts", "export const a = 1;"), ("app/b.ts", "export const b = 2;")],
        json!({"plugins": [{"name": "pf", "modes": ["development", "production"]}]}),
    );
    project.registry.library::<PerFile>("pf").unwrap();
    let lib: rules_rolldown::manifest::Library =
        serde_json::from_value(project.libraries[0].clone()).unwrap();
    let purpose = rules_rolldown::compile::Purpose::Link { sourcemap: false };
    let mut compiled = rules_rolldown::compile::compile_library(
        project.root(),
        &lib,
        Mode::Development,
        &project.registry,
        purpose,
    )
    .unwrap();
    CALLS.store(0, std::sync::atomic::Ordering::SeqCst);

    // Act: recompile only app/a.ts.
    rules_rolldown::compile::compile_again(
        project.root(),
        &lib,
        Mode::Development,
        &project.registry,
        purpose,
        "app/a.ts",
        &mut compiled,
    )
    .unwrap();

    // Assert: only the changed file was transformed.
    assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
}
