//! Type checks with the real compiler.

use anyhow::Result;
use library_graph::manifest::{Library, NpmPackage, TypecheckSpec, write_file};
use rolldown_typecheck::typecheck;
use serde_json::Map;
use std::collections::BTreeMap;
use tempfile::TempDir;

/// Files on disk, and the spec that checks the `//app` library among them.
struct Project {
    directory: TempDir,
    spec: TypecheckSpec,
}

impl Project {
    fn new() -> Project {
        Project {
            directory: tempfile::tempdir().unwrap(),
            spec: TypecheckSpec {
                library: "//app".into(),
                libraries: Vec::new(),
                packages: Vec::new(),
                types: BTreeMap::new(),
                options: Map::new(),
            },
        }
    }

    /// Adds `library` with `files` as its sources.
    fn library(mut self, files: &[(&str, &str)], library: Library) -> Project {
        self.write(files);
        let srcs = files.iter().map(|(path, _)| (path.to_string(), path.into())).collect();
        self.spec.libraries.push(Library { srcs, ..library });
        self
    }

    /// Adds an npm package whose id is `name@version`.
    fn package(mut self, id: &str, files: &[(&str, &str)], deps: &[(&str, &str)]) -> Project {
        let directory = format!("npm/{id}");
        for (path, code) in files {
            self.write(&[(&format!("{directory}/{path}"), code)]);
        }
        self.spec.packages.push(NpmPackage {
            id: id.into(),
            name: id.rsplit_once('@').unwrap().0.into(),
            directory: directory.into(),
            deps: strings(deps),
            exports: BTreeMap::new(),
        });
        self
    }

    fn write(&self, files: &[(&str, &str)]) {
        for (path, code) in files {
            write_file(&self.directory.path().join(path), code).unwrap();
        }
    }

    fn check(&self) -> Result<()> {
        typecheck(self.directory.path(), self.spec.clone())
    }

    fn check_error(&self) -> String {
        self.check().unwrap_err().to_string()
    }
}

fn strings(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
}

fn app(deps: &[(&str, &str)]) -> Library {
    Library { id: "//app".into(), deps: strings(deps), ..Default::default() }
}

const BUTTON: &str = "export type Props = { label: string };\nexport const button = (props: Props): number => props.label.length;";

/// A button library with one public file, and an app using it as `code` does.
fn button_project(code: &str) -> Project {
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts")])),
        ..Default::default()
    };
    Project::new()
        .library(&[("ui/button.ts", BUTTON), ("ui/private.ts", "export const hidden = 1;")], ui)
        .library(&[("app/main.tsx", code)], app(&[("@app/ui", "//ui")]))
}

/// An app that reads a number from `react`, which is JavaScript, and calls it text.
fn react_project() -> Project {
    let code = "import { read } from 'react';\nexport const text: string = read().color;";
    Project::new().library(&[("app/main.ts", code)], app(&[("react", "react@19.0.0")])).package(
        "react@19.0.0",
        &[("package.json", r#"{"name": "react"}"#), ("index.js", "")],
        &[],
    )
}

#[test]
fn typecheck_correct_use_passes() {
    // Arrange: an app using a named library through its export.
    let project =
        button_project("import { button } from '@app/ui/button';\nbutton({ label: 'go' });");

    // Act: check it.
    let result = project.check();

    // Assert: there is nothing to report.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_wrong_argument_fails() {
    // Arrange: an app passing a number where the library wants text.
    let project = button_project("import { button } from '@app/ui/button';\nbutton({ label: 3 });");

    // Act: check it.
    let error = project.check_error();

    // Assert: the error points at the app's source.
    assert!(error.contains("app/main.tsx(2,10): error TS2322"), "{error}");
}

#[test]
fn typecheck_library_without_main_module_fails() {
    // Arrange: a type imported by name from a library with two modules and no `exports`.
    let mut project =
        button_project("import type { Props } from '@app/ui';\nexport type Copy = Props;");
    project.spec.libraries[0].exports = None;

    // Act: check it.
    let error = project.check_error();

    // Assert: the name leads nowhere, as it does when linking.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_leaves_errors_in_dependencies_to_them() {
    // Arrange: a correct app whose dependency has a type error.
    let project =
        button_project("import { button } from '@app/ui/button';\nbutton({ label: 'go' });");
    project.write(&[("ui/button.ts", &format!("{BUTTON}\nexport const wrong: string = 1;"))]);

    // Act: check the app.
    let result = project.check();

    // Assert: it passes.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_package_without_types_fails() {
    // Arrange: an app importing plain JavaScript.
    let project = react_project();

    // Act: check it.
    let error = project.check_error();

    // Assert: the missing types are reported.
    assert!(error.contains("TS7016"), "{error}");
}

#[test]
fn typecheck_reads_types_packages_and_their_dependencies() {
    // Arrange: types for `react` in one package that build on another.
    let types = "import type { Style } from 'csstype';\nexport function read(): Style;";
    let mut project = react_project()
        .package(
            "@types/react@19.0.0",
            &[
                ("package.json", r#"{"name": "@types/react", "types": "index.d.ts"}"#),
                ("index.d.ts", types),
            ],
            &[("csstype", "csstype@3.0.0")],
        )
        .package(
            "csstype@3.0.0",
            &[
                ("package.json", r#"{"name": "csstype", "types": "index.d.ts"}"#),
                ("index.d.ts", "export type Style = { color: number };"),
            ],
            &[],
        );
    project.spec.types = strings(&[("@types/react", "@types/react@19.0.0")]);

    // Act: check it.
    let error = project.check_error();

    // Assert: the type from the second package reached the app.
    assert!(error.contains("Type 'number' is not assignable to type 'string'"), "{error}");
}

#[test]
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
    let project = Project::new().library(&files, app(&[]));

    // Act: check it.
    let result = project.check();

    // Assert: each import has the type of its loader.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_options_add_to_defaults() {
    // Arrange: code that only a stricter option rejects, with and without the option.
    let code = "export const first = (list: string[]): string => list[0];";
    let default = button_project(code);
    let mut strict = button_project(code);
    strict.spec.options.insert("noUncheckedIndexedAccess".into(), true.into());

    // Act: check both.
    let result = default.check();
    let error = strict.check_error();

    // Assert: only the second fails.
    assert!(result.is_ok(), "{result:?}");
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_dependency_uses_its_own_package_version() {
    // Arrange: a library exposing a value from version 1 of a package, and an app using version 2.
    let manifest = ("package.json", r#"{"types": "index.d.ts"}"#);
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        deps: strings(&[("pkg", "pkg@1.0.0")]),
        ..Default::default()
    };
    let code = "import { old } from '@app/ui';\nimport { value } from 'pkg';\nexport const both: [number, string] = [old, value];";
    let project = Project::new()
        .library(&[("ui/ui.ts", "import { value } from 'pkg';\nexport const old = value;")], ui)
        .library(&[("app/main.ts", code)], app(&[("@app/ui", "//ui"), ("pkg", "pkg@2.0.0")]))
        .package("pkg@1.0.0", &[manifest, ("index.d.ts", "export const value: number;")], &[])
        .package("pkg@2.0.0", &[manifest, ("index.d.ts", "export const value: string;")], &[]);

    // Act: check the app.
    let result = project.check();

    // Assert: each library got the types of the version it depends on.
    assert!(result.is_ok(), "{result:?}");
}
