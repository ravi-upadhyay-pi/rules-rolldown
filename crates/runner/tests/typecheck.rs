//! Type checks with the real compiler. Bazel and Buck2 run these; with Cargo, set `TSRS` to its
//! executable and pass `--include-ignored`.

mod common;

use common::Project;
use rules_rolldown::typecheck::typecheck;
use serde_json::{Value, json};
use std::env;
use std::path::PathBuf;

const BUTTON: &str = "export type Props = { label: string };\nexport const button = (props: Props): number => props.label.length;";

/// A button library with one public file, and an app using it as `code` does.
fn project(code: &str) -> Project {
    Project::new()
        .library(
            "//ui",
            &[("ui/button.ts", BUTTON), ("ui/private.ts", "export const hidden = 1;")],
            json!({"name": "@app/ui", "exports": {"./button": "ui/button.ts"}}),
        )
        .library("//app", &[("app/main.tsx", code)], json!({"deps": {"@app/ui": "//ui"}}))
}

fn check_with(project: &Project, extra: Value) -> anyhow::Result<()> {
    let mut spec = json!({
        "library": "//app", "libraries": project.libraries, "packages": project.packages,
        "types": {}, "options": {},
    });
    spec.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let tsrs = env::current_dir().unwrap().join(PathBuf::from(env::var_os("TSRS").unwrap()));
    typecheck(project.root(), serde_json::from_value(spec).unwrap(), &tsrs)
}

fn check(project: &Project) -> anyhow::Result<()> {
    check_with(project, json!({}))
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_correct_use_passes() {
    // Arrange: an app using a named library through its export.
    let project = project("import { button } from '@app/ui/button';\nbutton({ label: 'go' });");

    // Act: check it.
    let result = check(&project);

    // Assert: there is nothing to report.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_wrong_argument_fails() {
    // Arrange: an app passing a number where the library wants text.
    let project = project("import { button } from '@app/ui/button';\nbutton({ label: 3 });");

    // Act: check it.
    let error = check(&project).unwrap_err().to_string();

    // Assert: the error points at the app's source.
    assert!(error.contains("app/main.tsx(2,10): error TS2322"), "{error}");
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_library_without_main_module_fails() {
    // Arrange: a type imported by name from a library with two modules and no `exports`.
    let mut project = project("import type { Props } from '@app/ui';\nexport type Copy = Props;");
    project.libraries[0]["exports"] = json!(null);

    // Act: check it.
    let error = check(&project).unwrap_err().to_string();

    // Assert: the name leads nowhere, as it does when linking.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_leaves_errors_in_dependencies_to_them() {
    // Arrange: a correct app whose dependency has a type error.
    let project = project("import { button } from '@app/ui/button';\nbutton({ label: 'go' });");
    project.write(&[("ui/button.ts", &format!("{BUTTON}\nexport const wrong: string = 1;"))]);

    // Act: check the app.
    let result = check(&project);

    // Assert: it passes.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_reads_types_packages_and_their_dependencies() {
    // Arrange: JavaScript `react`, whose types are in one package and build on another.
    let project = project("import { read } from 'react';\nconst text: string = read().color;");
    let project = project
        .package(
            "react@19.0.0",
            &[("package.json", r#"{"name": "react"}"#), ("index.js", "")],
            json!({}),
        )
        .package(
            "@types/react@19.0.0",
            &[
                ("package.json", r#"{"name": "@types/react", "types": "index.d.ts"}"#),
                (
                    "index.d.ts",
                    "import type { Style } from 'csstype';\nexport function read(): Style;",
                ),
            ],
            json!({"csstype": "csstype@3.0.0"}),
        )
        .package(
            "csstype@3.0.0",
            &[
                ("package.json", r#"{"name": "csstype", "types": "index.d.ts"}"#),
                ("index.d.ts", "export type Style = { color: number };"),
            ],
            json!({}),
        );
    let mut project = project;
    project.libraries[1]["deps"]["react"] = json!("react@19.0.0");

    // Act: check without and with the types.
    let missing = check_with(&project, json!({"packages": project.packages[..1]}));
    let wrong = check_with(&project, json!({"types": {"@types/react": "@types/react@19.0.0"}}));

    // Assert: untyped packages are reported, and types reach through two packages.
    let missing = missing.unwrap_err().to_string();
    assert!(missing.contains("TS7016"), "{missing}");
    let wrong = wrong.unwrap_err().to_string();
    assert!(wrong.contains("Type 'number' is not assignable to type 'string'"), "{wrong}");
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_knows_what_assets_export() {
    // Arrange: a module importing a stylesheet, an image, and JSON.
    let code = "import './a.css';\nimport classes from './b.module.css';\nimport logo from './logo.svg';\nimport data from './data.json';\nexport const all: [string, string, number] = [classes.box, logo, data.size];";
    let files = [
        ("app/main.ts", code),
        ("app/a.css", ""),
        ("app/b.module.css", ""),
        ("app/logo.svg", ""),
        ("app/data.json", "{\"size\": 1}"),
    ];
    let project = Project::new().library("//app", &files, json!({}));

    // Act: check it.
    let result = check(&project);

    // Assert: each import has the type of its loader.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
#[cfg_attr(not(run_typecheck_tests), ignore = "needs TSRS")]
fn typecheck_options_add_to_defaults() {
    // Arrange: code that only a stricter option rejects.
    let project = project("export const first = (list: string[]): string => list[0];");

    // Act: check with the defaults and with the option.
    let default = check(&project);
    let strict = check_with(&project, json!({"options": {"noUncheckedIndexedAccess": true}}));

    // Assert: only the second fails.
    assert!(default.is_ok(), "{default:?}");
    assert!(strict.is_err());
}
