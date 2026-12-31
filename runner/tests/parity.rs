//! `prebundle = False`, `prebundle = True`, and dev builds must behave the same.

use rules_rolldown::manifest::Mode;
use serde_json::{Value, json};
use test_support::{FORMS, Form, Project, output};

#[test]
fn link_diamond_dependency_shares_one_store() {
    // Arrange: two libraries that both use a store with module-level state.
    let project = Project::new()
        .library("//store", &[("store/store.ts", "let count = 0;\nexport const next = (): number => ++count;")], json!({"name": "@app/store"}))
        .library("//left", &[("left/left.ts", "import { next } from '@app/store';\nexport const left = next();")], json!({"name": "@app/left", "deps": {"@app/store": "//store"}}))
        .library("//right", &[("right/right.ts", "import { next } from '@app/store';\nexport const right = next();")], json!({"name": "@app/right", "deps": {"@app/store": "//store"}}))
        .library("//app", &[("app/main.ts", "import { left } from '@app/left';\nimport { right } from '@app/right';\nlog(`${left} ${right}`);")], json!({"deps": {"@app/left": "//left", "@app/right": "//right"}}));

    // Act: run every form in both modes.
    let logs = Mode::ALL.map(|mode| project.run(mode));

    // Assert: the counter advanced once per user, so the store was not duplicated.
    assert_eq!(logs, [["1 2"], ["1 2"]]);
}

#[test]
fn link_side_effects_run_in_import_order() {
    // Arrange: modules that log while loading, some reached through another library.
    let project = Project::new()
        .library(
            "//setup",
            &[
                ("setup/index.ts", "import './first';\nimport './second';\nlog('setup');"),
                ("setup/first.ts", "log('first');"),
                ("setup/second.ts", "import './first';\nlog('second');"),
            ],
            json!({"name": "@app/setup", "exports": {".": "setup/index.ts"}}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import '@app/setup';\nlog('main');")],
            json!({"deps": {"@app/setup": "//setup"}}),
        );

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: dependencies ran first, each exactly once.
    assert_eq!(logs, ["first", "second", "setup", "main"]);
}

#[test]
fn link_declared_side_effect_free_module_is_dropped() {
    // Arrange: a barrel with one used module and one that logs while loading.
    let project = Project::new()
        .library(
            "//ui",
            &[
                (
                    "ui/index.ts",
                    "export { used } from './used';\nexport { unused } from './unused';",
                ),
                ("ui/used.ts", "export const used = 'used';"),
                ("ui/unused.ts", "log('unused loaded');\nexport const unused = 1;"),
            ],
            json!({"name": "@app/ui", "exports": {".": "ui/index.ts"}, "side_effects": []}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import { used } from '@app/ui';\nlog(used);")],
            json!({"deps": {"@app/ui": "//ui"}}),
        );

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the unused module never ran.
    assert_eq!(logs, ["used"]);
}

#[test]
fn link_styles_follow_module_order() {
    // Arrange: stylesheets imported from code and from other stylesheets, with an image.
    let project = Project::new()
        .library("//theme", &[
            ("theme/theme.css", "@import 'reset.css';\n.theme { background: url(./dot.png); }"),
            ("theme/reset.css", ".reset { margin: 0; }"),
            ("theme/dot.png", "png"),
        ], json!({"name": "@app/theme", "exports": {"./theme.css": "theme/theme.css"}}))
        .library("//ui", &[
            ("ui/button.ts", "import './button.css';\nexport const button = 'button';"),
            ("ui/button.css", ".button { color: red; }"),
        ], json!({"name": "@app/ui", "exports": {".": "ui/button.ts"}}))
        .library("//app", &[
            ("app/main.ts", "import '@app/theme/theme.css';\nimport { button } from '@app/ui';\nimport './app.css';\nlog(button);"),
            ("app/app.css", ".app { color: blue; }"),
        ], json!({"exports": {".": "app/main.ts"}, "deps": {"@app/theme": "//theme", "@app/ui": "//ui"}}));

    // Act: link both forms.
    let [raw, prebundled] =
        FORMS.map(|form| output(&project.link(form, Mode::Production).unwrap(), "app.css"));

    // Assert: same stylesheet, in cascade order, with the image copied.
    assert_eq!(raw, prebundled);
    let positions =
        [".reset", ".theme", "url(\"assets/dot-", ".button", ".app"].map(|text| raw.find(text));
    assert!(positions.is_sorted() && positions[0].is_some(), "{raw}");
}

#[test]
fn link_css_module_exports_class_names() {
    // Arrange: a component reading a scoped class name.
    let project = Project::new().library("//app", &[
        ("app/main.ts", "import styles from './box.module.css';\nlog(String(styles.box !== 'box' && styles.box.endsWith('box')));"),
        ("app/box.module.css", ".box { color: red; }"),
    ], json!({"exports": {".": "app/main.ts"}}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the class was renamed.
    assert_eq!(logs, ["true"]);
}

#[test]
fn compile_keeps_use_client_directive() {
    // Arrange: a client component.
    let project = Project::new().library(
        "//app",
        &[("app/main.tsx", "'use client';\nexport const main: number = 1;\nlog(String(main));")],
        json!({}),
    );

    // Act: link the prebundled form, which also writes the compiled module.
    let bundle = output(&project.link(Form::Prebundled, Mode::Production).unwrap(), "app.mjs");
    let raw = output(&project.link(Form::Raw, Mode::Production).unwrap(), "app.mjs");

    // Assert: the directive leads the compiled file and both bundles.
    let compiled_dir = project.root().join("out/0");
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(compiled_dir.join("index.json")).unwrap())
            .unwrap();
    let file = index["modules"]["app/main.tsx"]["file"].as_str().unwrap();
    let compiled = std::fs::read_to_string(compiled_dir.join(file)).unwrap();
    assert!(
        compiled.starts_with("\"use client\"") || compiled.starts_with("'use client'"),
        "{compiled}"
    );
    assert_eq!(raw, bundle);
    assert!(bundle.contains("use client"), "{bundle}");
}

#[test]
fn link_library_define_wins_over_bundle_define() {
    // Arrange: a library fixing one constant and leaving another to the bundle.
    let project = Project::new()
        .library(
            "//app",
            &[(
                "app/main.ts",
                "declare const A: string, B: string;\nlog(`${A} ${B} ${process.env.NODE_ENV}`);",
            )],
            json!({"define": {"A": "\"library\""}}),
        )
        .bundle(json!({"define": {"A": "\"bundle\"", "B": "\"bundle\""}}));

    // Act: run every form in both modes.
    let logs = Mode::ALL.map(|mode| project.run(mode));

    // Assert: mode reaches `NODE_ENV` and the library keeps its own value.
    assert_eq!(logs, [["library bundle development"], ["library bundle production"]]);
}

#[test]
fn link_dynamic_import_loads_split_chunk() {
    // Arrange: an app loading a module on demand.
    let project = Project::new().library(
        "//app",
        &[
            ("app/main.ts", "log('main');\nconst { lazy } = await import('./lazy');\nlog(lazy);"),
            ("app/lazy.ts", "export const lazy = 'lazy';"),
        ],
        json!({"exports": {".": "app/main.ts"}}),
    );

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the chunk loaded after the entry started.
    assert_eq!(logs, ["main", "lazy"]);
}

#[test]
fn link_strict_order_holds_across_chunks() {
    // Arrange: two entries sharing a module, each importing its own setup before it.
    let project = Project::new()
        .library(
            "//app",
            &[
                ("app/one.ts", "import './setup';\nimport './shared';\nlog('one');"),
                ("app/two.ts", "import './shared';\nlog('two');"),
                ("app/setup.ts", "log('setup');"),
                ("app/shared.ts", "log('shared');"),
            ],
            json!({}),
        )
        .bundle(json!({
            "entries": {
                "app": {"library": "//app", "path": "app/one.ts"},
                "two": {"library": "//app", "path": "app/two.ts"},
            },
            "strict_execution_order": true,
        }));

    // Act: run the first entry in every form.
    let logs = project.run(Mode::Production);

    // Assert: the shared chunk waited for the setup module.
    assert_eq!(logs, ["setup", "shared", "one"]);
}

#[test]
fn link_assets_and_json_are_modules() {
    // Arrange: imports of an image, JSON, text, and an overridden loader.
    let project = Project::new().library("//app", &[
        ("app/main.ts", "import text from './note.txt';\nimport data from './data.json';\nimport icon from './icon.svg';\nlog(`${text} ${data.value} ${icon}`);"),
        ("app/note.txt", "note"),
        ("app/data.json", "{\"value\": 7}"),
        ("app/icon.svg", "<svg/>"),
    ], json!({"exports": {".": "app/main.ts"}, "module_types": {".svg": "text"}}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: each file became its value.
    assert_eq!(logs, ["note 7 <svg/>"]);
}

#[test]
fn link_associate_exposes_private_files_without_second_copy() {
    // Arrange: a white-box test importing a private file and the public API that uses it.
    let project = Project::new()
        .library("//ui", &[
            ("ui/button.ts", "import { next } from './counter';\nexport const press = () => next();"),
            ("ui/counter.ts", "let count = 0;\nexport const next = () => ++count;"),
        ], json!({"name": "@app/ui", "exports": {".": "ui/button.ts"}}))
        .library("//app", &[("ui/button.test.ts", "import { next } from './counter';\nimport { press } from '@app/ui';\nlog(`${next()} ${press()}`);")], json!({"deps": {"@app/ui": "//ui"}}));

    // Act: link without and with the association.
    let error = project.link_error();
    let project = project.bundle(json!({"associates": ["//ui"]}));
    let logs = project.run(Mode::Development);

    // Assert: access needs the association, and both imports share one counter.
    assert!(error.contains("private to //ui"), "{error}");
    assert_eq!(logs, ["1 2"]);
}

#[test]
fn link_library_listed_twice_fails() {
    // Arrange: the same library in raw and prebundled form.
    let mut project =
        Project::new().library("//app", &[("app/main.ts", "log('main');")], json!({}));
    project.libraries.push(project.libraries[0].clone());

    // Act: link.
    let error = project.link_error();

    // Assert: one form per link.
    assert!(error.contains("linked twice"), "{error}");
}

#[test]
fn link_file_with_two_owners_fails() {
    // Arrange: two libraries listing one file.
    let shared = [("app/main.ts", "log('main');")];
    let project =
        Project::new().library("//app", &shared, json!({})).library("//other", &shared, json!({}));

    // Act: link.
    let error = project.link_error();

    // Assert: both owners are named.
    assert!(error.contains("belongs to both //app and //other"), "{error}");
}

#[test]
fn link_unsupported_platform_fails() {
    // Arrange: a browser-only library in a Node bundle.
    let project = Project::new()
        .library("//app", &[("app/main.ts", "log('main');")], json!({"platforms": ["browser"]}))
        .bundle(json!({"platform": "node"}));

    // Act: link.
    let error = project.link_error();

    // Assert: the platform is reported.
    assert!(error.contains("does not support platform Node"), "{error}");
}

#[test]
fn compile_does_not_read_dependencies() {
    // Arrange: a library whose dependency does not exist on disk.
    let project = Project::new().library(
        "//ui",
        &[(
            "ui/button.ts",
            "import { format } from '@app/missing';\nexport const button = format();",
        )],
        json!({"deps": {"@app/missing": "//missing"}}),
    );
    let library = serde_json::from_value(project.libraries[0].clone()).unwrap();

    // Act: compile it alone.
    let compiled = rules_rolldown::compile::compile_library(
        project.root(),
        &library,
        Mode::Production,
        &project.registry,
        rules_rolldown::compile::Purpose::Link { sourcemap: true },
    );

    // Assert: it succeeds, so upstream edits cannot invalidate it.
    assert!(compiled.is_ok(), "{compiled:?}");
}
