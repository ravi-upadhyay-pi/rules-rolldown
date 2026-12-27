//! The dependency check reads only a library's own files.

mod common;

use common::Project;
use serde_json::json;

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
    assert!(error.contains("`node:fs` does not exist in browsers"), "{error}");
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
