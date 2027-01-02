//! The dependency check reads only a library's own files.

use rules_rolldown::check::check;
use rules_rolldown::plugin::{HostContext, LibraryPlugin, Module};
use serde::Deserialize;
use serde_json::{Value, json};
use test_support::Project;

fn library(code: &str, extra: serde_json::Value) -> Project {
    Project::new()
        .library("//app", &[("app/main.tsx", code)], extra)
        .library(
            "//ui",
            &[("ui/ui.ts", ""), ("ui/private.ts", "")],
            json!({"name": "@app/ui", "exports": {".": "ui/ui.ts"}}),
        )
        .package("react@19.0.0", &[], json!({}))
}

#[test]
fn check_declared_imports_pass() {
    // Arrange: a value import, a type-only import, and JSX's implicit import, all declared.
    let project = library(
        "import type { Props } from '@app/ui';\nexport const main = (props: Props) => <p {...props} />;",
        json!({"deps": {"@app/ui": "//ui", "react": "react@19.0.0"}}),
    );

    // Act: check the library.
    let result = project.check("//app");

    // Assert: each dependency counts as used.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_undeclared_import_fails() {
    // Arrange: JSX without `react` in deps.
    let project = library("export const main = <p />;", json!({}));

    // Act: check the library.
    let error = project.check_error("//app");

    // Assert: the implicit import is reported.
    assert!(error.contains("`react/jsx-runtime` is not provided by `deps`"), "{error}");
}

#[test]
fn check_private_import_fails() {
    // Arrange: a relative import that reaches past another library's exports.
    let project = library("import '../ui/private';", json!({"deps": {"@app/ui": "//ui"}}));

    // Act: check the library.
    let error = project.check_error("//app");

    // Assert: the owner is named.
    assert!(error.contains("private to //ui"), "{error}");
}

#[test]
fn check_unused_dep_fails_unless_kept() {
    // Arrange: a dep that is never imported, with and without `keep_deps`.
    let unused = library("", json!({"deps": {"@app/ui": "//ui"}}));
    let kept = library("", json!({"deps": {"@app/ui": "//ui"}, "keep_deps": ["//ui"]}));

    // Act: check both.
    let error = unused.check_error("//app");
    let result = kept.check("//app");

    // Assert: only the kept one passes.
    assert!(error.contains("dep `@app/ui` is never imported"), "{error}");
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_node_builtin_fails_for_browser_library() {
    // Arrange: a Node import in a library for both platforms and in a Node-only one.
    let code = "import { readFileSync } from 'node:fs';\nreadFileSync('x');";
    let browser = library(code, json!({}));
    let node = library(code, json!({"platforms": ["node"]}));

    // Act: check both.
    let error = browser.check_error("//app");
    let result = node.check("//app");

    // Assert: only the library that claims browser support fails.
    assert!(error.contains("`node:fs` only exists in Node"), "{error}");
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_stylesheet_imports_count_as_uses() {
    // Arrange: a dependency used only from CSS.
    let project = Project::new()
        .library(
            "//app",
            &[
                ("app/main.ts", "import './app.css';"),
                ("app/app.css", "@import '@app/theme/base.css';"),
            ],
            json!({"deps": {"@app/theme": "//theme"}}),
        )
        .library(
            "//theme",
            &[("theme/base.css", "")],
            json!({"name": "@app/theme", "exports": {"./base.css": "theme/base.css"}}),
        );

    // Act: check the library.
    let result = project.check("//app");

    // Assert: it passes.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_css_url_with_query_and_fragment_resolves_asset() {
    // Arrange: a stylesheet referencing local assets with query and fragment suffixes.
    let files = [
        ("app/main.ts", "import './app.css';"),
        (
            "app/app.css",
            "@font-face { src: url('./font.woff#iefix'); }\n.a { background: url('./dot.png?v=1'); }",
        ),
        ("app/font.woff", "woff"),
        ("app/dot.png", "png"),
    ];
    let project = Project::new().library("//app", &files, json!({}));

    // Act: check the library.
    let result = project.check("//app");

    // Assert: suffixes do not break asset resolution.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_stylesheet_import_prefers_relative_file() {
    // Arrange: a folder with the same name and file as a dependency.
    let project = Project::new()
        .library(
            "//app",
            &[
                ("app/main.ts", "import './app.css';"),
                ("app/app.css", "@import 'theme/base.css';"),
                ("app/theme/base.css", ""),
            ],
            json!({"deps": {"theme": "//theme"}}),
        )
        .library(
            "//theme",
            &[("theme/base.css", "")],
            json!({"name": "theme", "exports": {"./base.css": "theme/base.css"}}),
        );

    // Act: check the library.
    let error = project.check_error("//app");

    // Assert: the folder was used, as it is when linking, so the dependency was not.
    assert!(error.contains("dep `theme` is never imported"), "{error}");
}

/// Gives meaning to `@text`, which TypeScript cannot parse, and provides `virtual:text`.
#[derive(Deserialize)]
struct Text {}

impl LibraryPlugin for Text {
    fn files(&self) -> Vec<String> {
        vec!["**/*.tsx".into()]
    }

    fn resolve(&self, _specifier: &str) -> anyhow::Result<Option<String>> {
        Ok(Some("text.ts".into()))
    }

    fn load(&self, _ctx: &HostContext, path: &str) -> anyhow::Result<Option<String>> {
        Ok((path == "text.ts").then(|| "export const text: string = '';".into()))
    }

    fn transform(&self, _ctx: &HostContext, module: &mut Module) -> anyhow::Result<()> {
        module.code = module.code.replace("@text", "import { text } from 'virtual:text';");
        Ok(())
    }
}

/// A library with the `text` plugin.
fn text_library(code: &str) -> Project {
    let plugin = json!({"name": "text", "modes": ["development", "production"], "virtual_modules": ["virtual:text"]});
    let mut project = library(code, json!({"plugins": [plugin]}));
    project.registry.library::<Text>("text").unwrap();
    project
}

#[test]
fn check_custom_syntax_and_virtual_module_pass() {
    // Arrange: code that only parses after the plugin changed it.
    let project = text_library("@text\nexport const main = text;");

    // Act: check the library.
    let result = project.check("//app");

    // Assert: it passes, with the virtual module it imports.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_type_import_of_virtual_module_passes() {
    // Arrange: an import that is gone before the plugin is asked about it.
    let project =
        text_library("import type { Text } from 'virtual:text';\nexport type Main = Text;");

    // Act: check the library.
    let result = project.check("//app");

    // Assert: the plugin's declaration is enough.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_wildcard_bundle_import_passes() {
    // Arrange: a library whose bundle plugin declares a wildcard virtual module.
    let project = Project::new().library(
        "//app",
        &[("app/main.ts", "import 'virtual:msg/one';")],
        json!({"bundle_imports": ["virtual:msg/*"]}),
    );

    // Act: check the library.
    let result = project.check("//app");

    // Assert: the declared wildcard covers the import.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_undeclared_import_from_plugin_output_fails() {
    // Arrange: an undeclared import next to the plugin's syntax.
    let project = text_library("@text\nimport { missing } from 'missing';\nmissing(text);");

    // Act: check the library.
    let error = project.check_error("//app");

    // Assert: it is reported, and nothing else is.
    assert!(error.contains("`missing` is not provided by `deps`"), "{error}");
    assert!(!error.contains("virtual:text"), "{error}");
}

#[test]
fn check_undeclared_type_import_fails() {
    // Arrange: every way to import only types, from packages that are not declared.
    let imports = [
        "import type { A } from 'missing';\nexport type Main = A;",
        "import { type A } from 'missing';\nexport type Main = A;",
        "export type { A } from 'missing';",
        "export type Main = import('missing').A;",
    ];

    // Act: check each.
    let errors = imports.map(|code| library(code, json!({})).check_error("//app"));

    // Assert: all are reported.
    for error in errors {
        assert!(error.contains("the types of `missing` are not provided"), "{error}");
    }
}

#[test]
fn check_private_type_import_fails() {
    // Arrange: a type from a file that the other library does not export.
    let code = "import type { A } from '../ui/private';\nimport '@app/ui';\nexport type Main = A;";
    let project = library(code, json!({"deps": {"@app/ui": "//ui"}}));

    // Act: check the library.
    let error = project.check_error("//app");

    // Assert: the owner is named.
    assert!(error.contains("private to //ui"), "{error}");
}

#[test]
fn check_type_import_from_declarations_passes() {
    // Arrange: types from `types`, from ambient modules, and from a file that is not a module.
    let code = "import type { A } from 'csstype';
import type { B } from '@scope/untyped/sub';
import type { C } from 'ambient';
import type { D } from './shader.glsl';
import type { E } from './shapes';
import type { F } from './shapes.js';
export type Main = A | B | C | D | E | F;";
    let types =
        json!({"csstype": "csstype@3.0.0", "@types/scope__untyped": "@types/scope__untyped@1.0.0"});
    let ambient = "declare module 'ambient' { export type C = 1; }\ndeclare module '*.glsl' { export type D = 1; }";
    let shapes = "export type E = 1;\nexport type F = 1;";
    let files =
        [("app/main.tsx", code), ("app/ambient.d.ts", ambient), ("app/shapes.d.ts", shapes)];
    let project = Project::new().library("//app", &files, json!({"types": types}));

    // Act: check the library.
    let result = project.check("//app");

    // Assert: it passes.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn check_test_may_import_private_files_and_node() {
    // Arrange: a test that needs both, checked as a library and as a test.
    let code = "import 'node:fs';\nimport '../ui/private';";
    let project = library(code, json!({"deps": {"@app/ui": "//ui"}, "platforms": ["browser"]}));
    let spec = |extra: Value| {
        let spec = json!({"library": project.libraries[0], "libraries": [project.libraries[1]], "packages": []});
        let mut spec = spec.as_object().unwrap().clone();
        spec.extend(extra.as_object().unwrap().clone());
        serde_json::from_value(Value::Object(spec)).unwrap()
    };
    let test = json!({"associates": ["//ui"], "allow_node_builtins": true});

    // Act: check both.
    let [as_library, as_test] =
        [json!({}), test].map(|extra| check(project.root(), spec(extra), &project.registry));

    // Assert: only the test passes.
    let error = format!("{:#}", as_library.unwrap_err());
    assert!(error.contains("only exists in Node") && error.contains("private to //ui"), "{error}");
    assert!(as_test.is_ok(), "{as_test:?}");
}

#[test]
fn check_type_only_node_builtin_passes_for_browser_and_neutral() {
    // Arrange: type-only imports of `node:*` modules across browser and neutral platforms.
    let imports = [
        "import type { Stats } from 'node:fs';\nexport type Main = Stats;",
        "import { type Stats } from 'node:fs';\nexport type Main = Stats;",
        "export type { Stats } from 'node:fs';",
        "export type Main = import('node:path').ParsedPath;",
    ];
    let platforms = [json!(["browser"]), json!(["neutral"])];

    // Act: check each import form on each non-Node platform.
    let results: Vec<_> = platforms
        .iter()
        .flat_map(|platform| {
            imports
                .iter()
                .map(move |code| library(code, json!({"platforms": platform})).check("//app"))
        })
        .collect();

    // Assert: erased type-only Node imports are allowed off Node.
    for result in results {
        assert!(result.is_ok(), "{result:?}");
    }
}

#[test]
fn check_mode_invariant_library_compiles_once() {
    // Arrange: a library with jsx: preserve and a plugin active in both modes that counts calls.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    #[derive(Deserialize)]
    struct Counter {}
    impl LibraryPlugin for Counter {
        fn files(&self) -> Vec<String> {
            vec!["**/*.ts".into()]
        }
        fn transform(&self, _ctx: &HostContext, _module: &mut Module) -> anyhow::Result<()> {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }
    let mut project = Project::new().library(
        "//app",
        &[("app/main.ts", "export const x = 1;")],
        json!({
            "tsconfig": {"jsx": "preserve"},
            "plugins": [{"name": "counter", "modes": ["development", "production"]}],
        }),
    );
    project.registry.library::<Counter>("counter").unwrap();
    CALLS.store(0, std::sync::atomic::Ordering::SeqCst);

    // Act: check the library.
    project.check("//app").unwrap();

    // Assert: the plugin ran only once because neither JSX nor plugins vary by mode.
    assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn check_precompiled_imports_skips_plugin() {
    // Arrange: a precompiled library whose index.json records its compiled imports.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    #[derive(Deserialize)]
    struct Counter {}
    impl LibraryPlugin for Counter {
        fn files(&self) -> Vec<String> {
            vec!["**/*.ts".into()]
        }
        fn transform(&self, _ctx: &HostContext, module: &mut Module) -> anyhow::Result<()> {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            module.code.push_str("\nexport const y = 2;");
            Ok(())
        }
    }
    let mut project = Project::new().library(
        "//app",
        &[("app/main.ts", "export const x = 1;")],
        json!({
            "tsconfig": {"jsx": "preserve"},
            "plugins": [{"name": "counter", "modes": ["development", "production"]}],
        }),
    );
    project.registry.library::<Counter>("counter").unwrap();
    let lib: rules_rolldown::manifest::Library =
        serde_json::from_value(project.libraries[0].clone()).unwrap();
    let out = project.root().join("compiled_dev");
    let compiled = rules_rolldown::compile::compile_library(
        project.root(),
        &lib,
        rules_rolldown::manifest::Mode::Development,
        &project.registry,
        rules_rolldown::compile::Purpose::Link { sourcemap: false },
    )
    .unwrap();
    rules_rolldown::compile::write_compiled(&compiled, &out).unwrap();
    CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
    let spec: rules_rolldown::manifest::CheckSpec = serde_json::from_value(json!({
        "library": project.libraries[0],
        "libraries": [],
        "packages": [],
        "compiled_dev": "compiled_dev",
    }))
    .unwrap();

    // Act: check using the precompiled directory.
    check(project.root(), spec, &project.registry).unwrap();

    // Assert: the plugin was not invoked again during check.
    assert_eq!(CALLS.load(std::sync::atomic::Ordering::SeqCst), 0);
}
