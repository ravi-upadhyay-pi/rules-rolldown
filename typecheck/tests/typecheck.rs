//! Type checks with the real compiler.

use anyhow::Result;
use library_graph::manifest::{Library, Loader, NpmPackage, Platform, TypecheckSpec, write_file};
use library_graph::tsconfig::{CheckOptions, EmitOptions, Jsx};
use rolldown_typecheck::typecheck;
use std::collections::BTreeMap;
use std::env;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};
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
                associates: Vec::new(),
                options: CheckOptions { lib: vec!["esnext".into()], ..Default::default() },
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
    fn package(self, id: &str, files: &[(&str, &str)], deps: &[(&str, &str)]) -> Project {
        self.package_with_exports(id, files, deps, &[])
    }

    /// Adds an npm package with explicit `exports` overrides.
    fn package_with_exports(
        mut self,
        id: &str,
        files: &[(&str, &str)],
        deps: &[(&str, &str)],
        exports: &[(&str, &str)],
    ) -> Project {
        let directory = format!("npm/{id}");
        for (path, code) in files {
            self.write(&[(&format!("{directory}/{path}"), code)]);
        }
        self.spec.packages.push(NpmPackage {
            id: id.into(),
            name: id.rsplit_once('@').unwrap().0.into(),
            directory: directory.into(),
            deps: strings(deps),
            exports: strings(exports),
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

fn app_with_types(deps: &[(&str, &str)], types: &[(&str, &str)]) -> Library {
    Library { id: "//app".into(), deps: strings(deps), types: strings(types), ..Default::default() }
}

/// Computes a relative path from `base` to `target` without changing process working directory.
fn relative_path(base: &Path, target: &Path) -> PathBuf {
    let base: Vec<_> = base.components().collect();
    let target: Vec<_> = target.components().collect();
    let shared = base.iter().zip(&target).take_while(|(left, right)| left == right).count();
    let mut path = PathBuf::new();
    for _ in &base[shared..] {
        path.push(Component::ParentDir);
    }
    for component in &target[shared..] {
        path.push(component);
    }
    path
}

/// A project with only the `//app` library.
fn app_project(files: &[(&str, &str)]) -> Project {
    Project::new().library(files, app(&[]))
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
fn react_project(types: &[(&str, &str)]) -> Project {
    let code = "import { read } from 'react';\nexport const text: string = read().color;";
    Project::new()
        .library(&[("app/main.ts", code)], app_with_types(&[("react", "react@19.0.0")], types))
        .package("react@19.0.0", &[("package.json", r#"{"name": "react"}"#), ("index.js", "")], &[])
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
    let project = react_project(&[]);

    // Act: check it.
    let error = project.check_error();

    // Assert: the missing types are reported.
    assert!(error.contains("TS7016"), "{error}");
}

#[test]
fn typecheck_reads_types_packages_and_their_dependencies() {
    // Arrange: types for `react` in one package that build on another.
    let types = "import type { Style } from 'csstype';\nexport function read(): Style;";
    let project = react_project(&[("@types/react", "@types/react@19.0.0")])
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

    // Act: check it.
    let error = project.check_error();

    // Assert: the type from the second package reached the app.
    assert!(error.contains("Type 'number' is not assignable to type 'string'"), "{error}");
}

#[test]
fn typecheck_knows_what_assets_export() {
    // Arrange: a module importing stylesheets, an image, and JSON.
    let code = "import './a.css';\nimport classes from './b.module.css';\nimport logo from './logo.svg';\nimport data from './data.json';\nexport const all: [string, string, number] = [classes.box, logo, data.size];";
    let files = [
        ("app/main.ts", code),
        ("app/a.css", ""),
        ("app/b.module.css", ""),
        ("app/logo.svg", ""),
        ("app/data.json", "{\"size\": 1}"),
    ];
    let project = app_project(&files);

    // Act: check it.
    let result = project.check();

    // Assert: each import has the type of its loader.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_css_module_exports_class_map() {
    // Arrange: a class name used as a number.
    let code = "import classes from './box.module.css';\nexport const box: number = classes.box;";
    let project = app_project(&[("app/main.ts", code), ("app/box.module.css", "")]);

    // Act: check it.
    let error = project.check_error();

    // Assert: class names are text.
    assert!(error.contains("Type 'string' is not assignable to type 'number'"), "{error}");
}

#[test]
fn typecheck_default_import_of_plain_css_fails() {
    // Arrange: class names imported from a stylesheet that is not a CSS module.
    let code = "import styles from './plain.css';\nexport const box = styles;";
    let project = app_project(&[("app/main.ts", code), ("app/plain.css", "")]);

    // Act: check it.
    let error = project.check_error();

    // Assert: it has no default export.
    assert!(error.contains("TS1192"), "{error}");
}

#[test]
fn typecheck_missing_css_fails_unless_unchecked() {
    // Arrange: an import of a stylesheet that is not in `srcs`, next to one that is.
    let files =
        [("app/main.ts", "import './plain.css';\nimport './missing.css';"), ("app/plain.css", "")];
    let checked = app_project(&files);
    let mut unchecked = app_project(&files);
    unchecked.spec.options.no_unchecked_side_effect_imports = Some(false);

    // Act: check with and without the option.
    let error = checked.check_error();
    let result = unchecked.check();

    // Assert: only the missing file is reported, and only by default.
    assert!(error.contains("'./missing.css'") && !error.contains("'./plain.css'"), "{error}");
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_assets_of_dependencies_follow_exports() {
    // Arrange: a library exporting one of its images, and a package with a stylesheet.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./logo.svg", "ui/logo.svg")])),
        ..Default::default()
    };
    let code = "import 'pkg/style.css';\nimport logo from '@app/ui/logo.svg';\nimport same from '../ui/logo.svg';\nexport const logos: string[] = [logo, same];";
    let project = |code: &str| {
        Project::new()
            .library(&[("ui/logo.svg", ""), ("ui/private.svg", "")], ui.clone())
            .library(&[("app/main.ts", code)], app(&[("@app/ui", "//ui"), ("pkg", "pkg@1.0.0")]))
            .package("pkg@1.0.0", &[("package.json", "{}"), ("style.css", "")], &[])
    };

    // Act: import what is exported, and then a private image.
    let result = project(code).check();
    let error = project("import '../ui/private.svg';").check_error();

    // Assert: only the private one fails.
    assert!(result.is_ok(), "{result:?}");
    assert!(error.contains("'../ui/private.svg'"), "{error}");
}

#[test]
fn typecheck_associate_private_file_passes() {
    // Arrange: a test importing a private file of the library it tests.
    let mut project = button_project(
        "import { hidden } from '../ui/private';\nexport const copy: number = hidden;",
    );
    project.spec.associates = vec!["//ui".into()];

    // Act: check it.
    let result = project.check();

    // Assert: the file resolves.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_without_typescript_passes() {
    // Arrange: a library with only a stylesheet.
    let project = app_project(&[("app/main.css", "")]);

    // Act: check it.
    let result = project.check();

    // Assert: there is nothing to report.
    assert!(result.is_ok(), "{result:?}");
}

/// Checks `code` with default options, and then with `configure` applied.
fn check_with(code: &str, configure: impl FnOnce(&mut CheckOptions)) -> [Result<()>; 2] {
    let default = app_project(&[("app/main.ts", code)]);
    let mut configured = app_project(&[("app/main.ts", code)]);
    configure(&mut configured.spec.options);
    [default.check(), configured.check()]
}

#[test]
fn typecheck_dom_globals_need_dom_lib() {
    // Arrange: code using globals of browsers.
    let code = "export const title = [window.name, document.title];";

    // Act: check it with the default libraries of the tests, and with those of browsers.
    let [without, with] = check_with(code, |options| {
        options.lib = ["esnext", "dom", "dom.iterable"].map(String::from).to_vec();
    });

    // Assert: the globals exist only with `dom`.
    let error = without.unwrap_err().to_string();
    assert!(error.contains("'window'") && error.contains("'document'"), "{error}");
    assert!(with.is_ok(), "{with:?}");
}

#[test]
fn typecheck_no_unchecked_indexed_access_fails() {
    // Arrange: an element used as if it always existed.
    let code = "export const first = (list: string[]): string => list[0];";

    // Act: check it with and without the option.
    let [without, with] = check_with(code, |options| options.no_unchecked_indexed_access = true);

    // Assert: only the option rejects it.
    assert!(without.is_ok(), "{without:?}");
    assert!(with.unwrap_err().to_string().contains("TS2322"));
}

#[test]
fn typecheck_exact_optional_property_types_fails() {
    // Arrange: `undefined` stored in an optional property.
    let code = "export const props: { label?: string } = { label: undefined };";

    // Act: check it with and without the option.
    let [without, with] = check_with(code, |options| options.exact_optional_property_types = true);

    // Assert: only the option rejects it.
    assert!(without.is_ok(), "{without:?}");
    assert!(with.unwrap_err().to_string().contains("TS2375"));
}

#[test]
fn typecheck_erasable_syntax_only_fails() {
    // Arrange: an enum, which is more than a type.
    let code = "export enum Color { Red }";

    // Act: check it with and without the option.
    let [without, with] = check_with(code, |options| options.erasable_syntax_only = true);

    // Assert: only the option rejects it.
    assert!(without.is_ok(), "{without:?}");
    assert!(with.unwrap_err().to_string().contains("TS1294"));
}

#[test]
fn typecheck_isolated_declarations_fails() {
    // Arrange: an export whose type is inferred.
    let code = "const count = (): number => 1;\nexport const total = count();";

    // Act: check it with and without the option.
    let [without, with] = check_with(code, |options| options.isolated_declarations = true);

    // Assert: only the option rejects it.
    assert!(without.is_ok(), "{without:?}");
    assert!(with.unwrap_err().to_string().contains("TS9010"));
}

/// Checks `code` as the only module of a library compiled with `tsconfig`.
fn check_emit(code: &str, tsconfig: EmitOptions) -> Result<()> {
    Project::new().library(&[("app/main.ts", code)], Library { tsconfig, ..app(&[]) }).check()
}

#[test]
fn typecheck_verbatim_module_syntax_fails() {
    // Arrange: a type imported without `type`.
    let mut project =
        button_project("import { Props } from '@app/ui/button';\nexport type Copy = Props;");
    let default = project.check();
    project.spec.libraries[1].tsconfig.verbatim_module_syntax = true;

    // Act: check it with the option.
    let error = project.check_error();

    // Assert: only the option rejects it.
    assert!(default.is_ok(), "{default:?}");
    assert!(error.contains("TS1484"), "{error}");
}

#[test]
fn typecheck_strict_false_allows_implicit_any() {
    // Arrange: a parameter without a type.
    let code = "export const echo = (value) => value;";

    // Act: check it by default and without `strict`.
    let error = check_emit(code, EmitOptions::default()).unwrap_err().to_string();
    let result = check_emit(code, EmitOptions { strict: Some(false), ..Default::default() });

    // Assert: only strict checking rejects it.
    assert!(error.contains("TS7006"), "{error}");
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_accepts_every_target() {
    // Arrange: every edition that the build rules accept.
    let targets = (2015..=2026).map(|year| format!("es{year}")).chain(["esnext".to_string()]);

    // Act: check a module for each.
    let results = targets.map(|target| {
        check_emit("export {};", EmitOptions { target: Some(target), ..Default::default() })
    });
    let result: Result<Vec<_>> = results.collect();

    // Assert: none has an error.
    assert!(result.is_ok(), "{result:?}");
}

/// An app rendering an element with a fake `preact`.
fn preact_project(jsx: Jsx) -> Project {
    let types = "export namespace h { namespace JSX { interface IntrinsicElements { b: { title?: string } } } }\nexport function h(...args: unknown[]): unknown;\nexport function Fragment(): unknown;";
    let tsconfig = EmitOptions {
        jsx,
        jsx_factory: Some("h".into()),
        jsx_fragment_factory: Some("Fragment".into()),
        ..Default::default()
    };
    let code =
        "import { h, Fragment } from 'preact';\nexport const view = <><b title=\"hi\" /></>;";
    Project::new()
        .library(
            &[("app/main.tsx", code)],
            Library { tsconfig, ..app(&[("preact", "preact@10.0.0")]) },
        )
        .package(
            "preact@10.0.0",
            &[("package.json", r#"{"types": "index.d.ts"}"#), ("index.d.ts", types)],
            &[],
        )
}

#[test]
fn typecheck_jsx_factory_types_elements() {
    // Arrange: an app rendering with `h`, and one with an attribute of the wrong type.
    let project = preact_project(Jsx::React);
    let wrong = preact_project(Jsx::React);
    wrong.write(&[(
        "app/main.tsx",
        "import { h } from 'preact';\nexport const view = <b title={1} />;",
    )]);

    // Act: check both.
    let result = project.check();
    let error = wrong.check_error();

    // Assert: elements have the types of the factory.
    assert!(result.is_ok(), "{result:?}");
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_jsx_preserve_passes() {
    // Arrange: an app whose JSX is left for another tool.
    let project = preact_project(Jsx::Preserve);

    // Act: check it.
    let result = project.check();

    // Assert: its elements are still typed.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_many_files_reports_every_error_in_order() {
    // Arrange: enough files to be checked in parallel, each with an error.
    let files: Vec<_> = (0..100)
        .map(|index| {
            (format!("app/file{index:03}.ts"), format!("export const n{index}: string = 1;"))
        })
        .collect();
    let files: Vec<_> = files.iter().map(|(path, code)| (path.as_str(), code.as_str())).collect();
    let project = app_project(&files);

    // Act: check them.
    let error = project.check_error();

    // Assert: there is one error per file, in order.
    let reported: Vec<_> =
        error.lines().filter_map(|line| line.split_once('(')).map(|(path, _)| path).collect();
    let expected: Vec<_> = files.iter().map(|(path, _)| *path).collect();
    assert_eq!(reported, expected);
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

#[test]
fn typecheck_exports_of_typescript_sources_pass() {
    // Arrange: a library and a package that both export `.ts` files under other names.
    let code = "import { button } from '@app/ui/button';\nimport { greeting } from 'greeting';\nexport const out: [number, string] = [button({ label: 'hi' }), greeting];";
    let mut project = button_project(code).package_with_exports(
        "greeting@1.0.0",
        &[
            ("package.json", r#"{"name": "greeting"}"#),
            ("index.ts", "export const greeting: string = 'hello';"),
        ],
        &[],
        &[(".", "index.ts")],
    );
    project.spec.libraries[1].deps.insert("greeting".into(), "greeting@1.0.0".into());

    // Act: check the app.
    let result = project.check();

    // Assert: both resolve.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_libraries_use_their_own_types_versions() {
    // Arrange: `//ui` pairs untyped `pkg` with `@types/pkg@1.0.0` (number), while `//app` pairs it
    // with `@types/pkg@2.0.0` (string).
    let js = &[("package.json", r#"{"name": "pkg"}"#), ("index.js", "")];
    let types_manifest = ("package.json", r#"{"name": "@types/pkg", "types": "index.d.ts"}"#);
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        deps: strings(&[("pkg", "pkg@1.0.0")]),
        types: strings(&[("@types/pkg", "@types/pkg@1.0.0")]),
        ..Default::default()
    };
    let code = "import { old } from '@app/ui';\nimport { value } from 'pkg';\nexport const both: [number, string] = [old, value];";
    let project = Project::new()
        .library(&[("ui/ui.ts", "import { value } from 'pkg';\nexport const old = value;")], ui)
        .library(
            &[("app/main.ts", code)],
            app_with_types(
                &[("@app/ui", "//ui"), ("pkg", "pkg@2.0.0")],
                &[("@types/pkg", "@types/pkg@2.0.0")],
            ),
        )
        .package("pkg@1.0.0", js, &[])
        .package("pkg@2.0.0", js, &[])
        .package("@types/pkg@1.0.0", &[types_manifest, ("index.d.ts", "export const value: number;")], &[])
        .package("@types/pkg@2.0.0", &[types_manifest, ("index.d.ts", "export const value: string;")], &[]);

    // Act: check the app.
    let result = project.check();

    // Assert: each library resolved its own `@types/pkg` version.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_transitive_types_from_own_types_resolves() {
    // Arrange: `//app` declares `@types/react-dom`, which transitively depends on `@types/react`.
    let project = react_project(&[("@types/react-dom", "@types/react-dom@19.0.0")])
        .package(
            "@types/react-dom@19.0.0",
            &[
                ("package.json", r#"{"name": "@types/react-dom", "types": "index.d.ts"}"#),
                ("index.d.ts", ""),
            ],
            &[("@types/react", "@types/react@19.0.0")],
        )
        .package(
            "@types/react@19.0.0",
            &[
                ("package.json", r#"{"name": "@types/react", "types": "index.d.ts"}"#),
                ("index.d.ts", "export function read(): { color: string };"),
            ],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: `@types/react` is found through `//app`'s own `types` closure.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_unrelated_library_types_do_not_leak() {
    // Arrange: `//ui` declares `@types/react`, while `//app` imports untyped `react` with no `types`.
    let ui = Library {
        id: "//ui".into(),
        types: strings(&[("@types/react", "@types/react@19.0.0")]),
        ..Default::default()
    };
    let project = react_project(&[])
        .library(&[("ui/ui.ts", "export const ok = 1;")], ui)
        .package(
            "@types/react@19.0.0",
            &[
                ("package.json", r#"{"name": "@types/react", "types": "index.d.ts"}"#),
                ("index.d.ts", "export function read(): { color: string };"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: `//app` cannot borrow `//ui`'s `@types/react` package.
    assert!(error.contains("TS7016"), "{error}");
}

#[test]
fn typecheck_type_reference_prefers_direct_self_typed_dep_over_transitive_types() {
    // Arrange: `//app` directly depends on self-typed `foo@2.0.0` (global `FooTag = string`),
    // while its `types` package `@types/bar` transitively depends on `@types/foo@1.0.0` (number).
    let code = "/// <reference types=\"foo\" />\nexport const tag: FooTag = 'v2';";
    let project = Project::new()
        .library(
            &[("app/main.ts", code)],
            app_with_types(&[("foo", "foo@2.0.0")], &[("@types/bar", "@types/bar@1.0.0")]),
        )
        .package(
            "foo@2.0.0",
            &[
                ("package.json", r#"{"name": "foo", "types": "index.d.ts"}"#),
                ("index.d.ts", "declare type FooTag = string;"),
            ],
            &[],
        )
        .package(
            "@types/bar@1.0.0",
            &[("package.json", r#"{"name": "@types/bar", "types": "index.d.ts"}"#), ("index.d.ts", "")],
            &[("@types/foo", "@types/foo@1.0.0")],
        )
        .package(
            "@types/foo@1.0.0",
            &[
                ("package.json", r#"{"name": "@types/foo", "types": "index.d.ts"}"#),
                ("index.d.ts", "declare type FooTag = number;"),
            ],
            &[],
        );

    // Act: check the app.
    let result = project.check();

    // Assert: direct `foo@2.0.0` wins over transitive `@types/foo@1.0.0`.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_relative_import_of_private_library_file_fails() {
    // Arrange: `//app` tries to bypass `//ui`'s `exports` using a relative path to `ui/private.ts`.
    let project =
        button_project("import { hidden } from '../ui/private';\nexport const copy = hidden;");

    // Act: check the app.
    let error = project.check_error();

    // Assert: private cross-library file is rejected.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_relative_import_of_undeclared_library_fails() {
    // Arrange: `//app` imports an all-public sibling library via relative path without declaring it in `deps`.
    let sibling = Library { id: "//sibling".into(), ..Default::default() };
    let project = Project::new()
        .library(&[("sibling/util.ts", "export const secret = 1;")], sibling)
        .library(
            &[("app/main.ts", "import { secret } from '../sibling/util';\nexport const copy = secret;")],
            app(&[]),
        );

    // Act: check the app.
    let error = project.check_error();

    // Assert: undeclared cross-library relative import is rejected.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_rooted_src_and_npm_imports_fail() {
    // Arrange: `//app` tries rooted `/src/...` and `/npm/...` virtual paths.
    let code = "import { hidden } from '/src/ui/private.ts';\nimport { secret } from '/npm/0/node_modules/secret/index.d.ts';\nexport const both = [hidden, secret];";
    let project = button_project(code).package(
        "secret@1.0.0",
        &[
            ("package.json", r#"{"name": "secret", "types": "index.d.ts"}"#),
            ("index.d.ts", "export const secret = 1;"),
        ],
        &[],
    );

    // Act: check the app.
    let error = project.check_error();

    // Assert: both rooted virtual paths are rejected.
    assert!(error.contains("'/src/ui/private.ts'"), "{error}");
    assert!(error.contains("'/npm/0/node_modules/secret/index.d.ts'"), "{error}");
}

#[test]
fn typecheck_relative_type_reference_to_private_file_fails() {
    // Arrange: `//app` uses a relative triple-slash type reference to a private file in `//ui`.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[("ui/button.ts", BUTTON), ("ui/private.d.ts", "export {};")],
            ui,
        )
        .library(
            &[("app/main.ts", "/// <reference types=\"../ui/private\" />\nexport const ok = 1;")],
            app(&[("@app/ui", "//ui")]),
        );

    // Act: check the app.
    let error = project.check_error();

    // Assert: the private file cannot be loaded via a relative type reference directive.
    assert!(error.contains("TS2688"), "{error}");
}

#[test]
fn typecheck_package_parent_traversal_cannot_escape_package() {
    // Arrange: `pkg` tries to star-re-export from another npm package via `../../../1/node_modules/...`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { secret } from 'pkg';\nexport const out = secret;")],
            app(&[("pkg", "pkg@1.0.0")]),
        )
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r#"{"name": "pkg", "types": "index.d.ts"}"#),
                ("index.d.ts", "export * from '../../../1/node_modules/other';"),
            ],
            &[],
        )
        .package(
            "other@1.0.0",
            &[
                ("package.json", r#"{"name": "other", "types": "index.d.ts"}"#),
                ("index.d.ts", "export const secret: number;"),
            ],
            &[],
        );

    // Act: check the app.
    let error = project.check_error();

    // Assert: the cross-package traversal is blocked, so `pkg` does not export `secret`.
    assert!(error.contains("TS2305"), "{error}");
}

#[test]
fn typecheck_package_types_field_parent_traversal_is_blocked() {
    // Arrange: an npm package's `package.json` points `types` outside its directory with `..`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { secret } from 'pkg';\nexport const out: number = secret;")],
            app(&[("pkg", "pkg@1.0.0")]),
        )
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r#"{"name": "pkg", "types": "../../outside.d.ts"}"#),
                ("index.js", ""),
            ],
            &[],
        );
    project.write(&[("outside.d.ts", "export const secret: number;")]);

    // Act: check the app.
    let error = project.check_error();

    // Assert: traversal outside the package directory is rejected and `pkg` has no types.
    assert!(error.contains("TS7016"), "{error}");
}

#[test]
fn typecheck_private_library_subpath_does_not_fall_through_to_types_package() {
    // Arrange: `//ui` is named `ui` and exports only `./button`; `//app` imports private
    // `ui/private` while also having `@types/ui` with a `private.d.ts`.
    let ui = Library {
        id: "//ui".into(),
        name: "ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(&[("ui/button.ts", BUTTON), ("ui/private.ts", "export const hidden = 1;")], ui)
        .library(
            &[("app/main.ts", "import { hidden } from 'ui/private';\nexport const out = hidden;")],
            app_with_types(&[("ui", "//ui")], &[("@types/ui", "@types/ui@1.0.0")]),
        )
        .package(
            "@types/ui@1.0.0",
            &[
                ("package.json", r#"{"name": "@types/ui", "types": "index.d.ts"}"#),
                ("index.d.ts", "export {};"),
                ("private.d.ts", "export const hidden: number;"),
            ],
            &[],
        );

    // Act: check the app.
    let error = project.check_error();

    // Assert: the forbidden subpath fails instead of falling through to `@types/ui`.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_relative_root_path_passes() {
    // Arrange: a valid project passed via a relative `root` path.
    let project =
        button_project("import { button } from '@app/ui/button';\nbutton({ label: 'go' });");
    let relative_root = relative_path(&env::current_dir().unwrap(), project.directory.path());
    assert!(!relative_root.is_absolute());

    // Act: typecheck using the relative root.
    let result = typecheck(&relative_root, project.spec.clone());

    // Assert: normalizing `root` makes typecheck succeed.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_self_typed_package_resolves_types_for_untyped_peer_dep() {
    // Arrange: `my-ui` ships `.d.ts` importing `Color` from untyped peer `react@19.0.0` without
    // declaring `@types/react` itself; `//app` provides `@types/react@19.0.0`.
    let code = "import { getColor } from 'my-ui';\nexport const text: string = getColor().value;";
    let project = Project::new()
        .library(
            &[("app/main.ts", code)],
            app_with_types(
                &[("my-ui", "my-ui@1.0.0"), ("react", "react@19.0.0")],
                &[("@types/react", "@types/react@19.0.0")],
            ),
        )
        .package(
            "my-ui@1.0.0",
            &[
                ("package.json", r#"{"name": "my-ui", "types": "index.d.ts"}"#),
                ("index.d.ts", "import type { Color } from 'react';\nexport function getColor(): Color;"),
            ],
            &[("react", "react@19.0.0")],
        )
        .package(
            "react@19.0.0",
            &[("package.json", r#"{"name": "react"}"#), ("index.js", "")],
            &[],
        )
        .package(
            "@types/react@19.0.0",
            &[
                ("package.json", r#"{"name": "@types/react", "types": "index.d.ts"}"#),
                ("index.d.ts", "export type Color = { value: number };"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: `my-ui` resolved `Color` via `//app`'s `@types/react` and caught the mismatch.
    assert!(error.contains("Type 'number' is not assignable to type 'string'"), "{error}");
}

#[test]
fn typecheck_self_typed_packages_keep_per_library_types_versions_isolated() {
    // Arrange: `//ui` reaches `pkg-a@1` -> untyped `react@18` with `@types/react@18` (number),
    // while `//app` reaches `pkg-b@2` -> untyped `react@19` with `@types/react@19` (string).
    let js = &[("package.json", r#"{"name": "react"}"#), ("index.js", "")];
    let types_manifest = ("package.json", r#"{"name": "@types/react", "types": "index.d.ts"}"#);
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        deps: strings(&[("pkg-a", "pkg-a@1.0.0"), ("react", "react@18.0.0")]),
        types: strings(&[("@types/react", "@types/react@18.0.0")]),
        ..Default::default()
    };
    let app_code = "import { oldVal } from '@app/ui';\nimport { readB } from 'pkg-b';\nexport const both: [number, string] = [oldVal, readB().value];";
    let project = Project::new()
        .library(
            &[("ui/ui.ts", "import { readA } from 'pkg-a';\nexport const oldVal = readA().value;")],
            ui,
        )
        .library(
            &[("app/main.ts", app_code)],
            app_with_types(
                &[("@app/ui", "//ui"), ("pkg-b", "pkg-b@2.0.0"), ("react", "react@19.0.0")],
                &[("@types/react", "@types/react@19.0.0")],
            ),
        )
        .package(
            "pkg-a@1.0.0",
            &[
                ("package.json", r#"{"name": "pkg-a", "types": "index.d.ts"}"#),
                ("index.d.ts", "import type { Val } from 'react';\nexport function readA(): Val;"),
            ],
            &[("react", "react@18.0.0")],
        )
        .package(
            "pkg-b@2.0.0",
            &[
                ("package.json", r#"{"name": "pkg-b", "types": "index.d.ts"}"#),
                ("index.d.ts", "import type { Val } from 'react';\nexport function readB(): Val;"),
            ],
            &[("react", "react@19.0.0")],
        )
        .package("react@18.0.0", js, &[])
        .package("react@19.0.0", js, &[])
        .package(
            "@types/react@18.0.0",
            &[types_manifest, ("index.d.ts", "export type Val = { value: number };")],
            &[],
        )
        .package(
            "@types/react@19.0.0",
            &[types_manifest, ("index.d.ts", "export type Val = { value: string };")],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: `pkg-a` used `//ui`'s `@types/react@18` and `pkg-b` used `//app`'s `@types/react@19`.
    assert!(result.is_ok(), "{result:?}");
}

fn js_with_dts_project(code: &str) -> Project {
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./widget", "ui/widget.js")])),
        ..Default::default()
    };
    Project::new()
        .library(
            &[
                ("ui/widget.js", "export const widget = 1;"),
                ("ui/widget.d.ts", "export const widget: number;"),
                ("ui/private.js", "export const secret = 2;"),
                ("ui/private.d.ts", "export const secret: number;"),
            ],
            ui,
        )
        .library(&[("app/main.ts", code)], app(&[("@app/ui", "//ui")]))
}

#[test]
fn typecheck_relative_import_of_exported_js_with_sibling_dts_passes() {
    // Arrange: `//app` imports an exported JS file via relative path that resolves to its sibling `.d.ts`.
    let project =
        js_with_dts_project("import { widget } from '../ui/widget';\nexport const n: number = widget;");

    // Act: check `//app`.
    let result = project.check();

    // Assert: the sibling `.d.ts` of the exported JS file is allowed.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_relative_import_of_private_js_with_sibling_dts_fails() {
    // Arrange: `//app` imports an unexported JS file's sibling `.d.ts` via relative path.
    let project =
        js_with_dts_project("import { secret } from '../ui/private';\nexport const n: number = secret;");

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: the private `.d.ts` with no public JS export is rejected.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_bare_package_subpath_traversal_cannot_cross_slots() {
    // Arrange: `//app` depends on `pkg@1.0.0` (slot 0) and tries to reach undeclared `other@1.0.0`
    // (slot 1) via a bare subpath with `..` segments.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { secret } from 'pkg/../../../1/node_modules/other';\nexport const out = secret;")],
            app(&[("pkg", "pkg@1.0.0")]),
        )
        .package("pkg@1.0.0", &[("package.json", r#"{"name": "pkg"}"#), ("index.d.ts", "")], &[])
        .package(
            "other@1.0.0",
            &[
                ("package.json", r#"{"name": "other", "types": "index.d.ts"}"#),
                ("index.d.ts", "export const secret: number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: normalized cross-slot package subpath is rejected.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_package_types_reference_cannot_cross_slots() {
    // Arrange: `pkg@1.0.0` (slot 0) points `package.json` `types` at `other@1.0.0` (slot 1),
    // referenced via a triple-slash type reference directive from `//app`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "/// <reference types=\"pkg\" />\nexport const out: Secret = 1;")],
            app(&[("pkg", "pkg@1.0.0")]),
        )
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r#"{"name": "pkg", "types": "../../../1/node_modules/other/index.d.ts"}"#),
                ("index.js", ""),
            ],
            &[],
        )
        .package(
            "other@1.0.0",
            &[
                ("package.json", r#"{"name": "other", "types": "index.d.ts"}"#),
                ("index.d.ts", "declare type Secret = number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: the cross-slot `types` target is rejected by the type-reference directive boundary.
    assert!(error.contains("TS2688"), "{error}");
}

#[test]
fn typecheck_relative_import_across_cells_fails() {
    // Arrange: `cell_a//ui:a` depends on `cell_b//ui:b` and tries to import its public file via `..`.
    let lib_a = Library {
        id: "cell_a//ui:a".into(),
        deps: strings(&[("other", "cell_b//ui:b")]),
        ..Default::default()
    };
    let lib_b = Library {
        id: "cell_b//ui:b".into(),
        name: "@other/ui".into(),
        exports: Some(strings(&[(".", "cell_b/ui/b.ts")])),
        ..Default::default()
    };
    let mut project = Project::new()
        .library(
            &[("cell_a/ui/a.ts", "import { value } from '../../cell_b/ui/b';\nexport const out = value;")],
            lib_a,
        )
        .library(&[("cell_b/ui/b.ts", "export const value = 1;")], lib_b);
    project.spec.library = "cell_a//ui:a".into();

    // Act: check `cell_a//ui:a`.
    let error = project.check_error();

    // Assert: relative imports cannot cross cell boundaries.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_package_symlink_escape_fails() {
    // Arrange: `pkg/index.d.ts` is a symlink targeting a declaration file outside the package root.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { secret } from 'pkg';\nexport const out: number = secret;")],
            app(&[("pkg", "pkg@1.0.0")]),
        )
        .package("pkg@1.0.0", &[("package.json", r#"{"name": "pkg"}"#)], &[]);
    project.write(&[("outside.d.ts", "export const secret: number;")]);
    symlink(
        project.directory.path().join("outside.d.ts"),
        project.directory.path().join("npm/pkg@1.0.0/index.d.ts"),
    )
    .unwrap();

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: the escaped symlink is hidden from the type checker.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_package_exports_override_traversal_fails() {
    // Arrange: `pkg`'s `exports` override points outside the package root into `other`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { secret } from 'pkg';\nexport const out: number = secret;")],
            app(&[("pkg", "pkg@1.0.0")]),
        )
        .package_with_exports(
            "pkg@1.0.0",
            &[("package.json", r#"{"name": "pkg"}"#)],
            &[],
            &[(".", "../other@1.0.0/index.d.ts")],
        )
        .package(
            "other@1.0.0",
            &[
                ("package.json", r#"{"name": "other", "types": "index.d.ts"}"#),
                ("index.d.ts", "export const secret: number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: unsafe export override is rejected.
    assert!(error.contains("TS2307"), "{error}");
}

fn conditional_platform_project(platforms: Vec<Platform>, code: &str) -> Project {
    let app = Library {
        id: "//app".into(),
        deps: strings(&[("pkg", "pkg@1.0.0")]),
        platforms,
        ..Default::default()
    };
    Project::new().library(&[("app/main.ts", code)], app).package(
        "pkg@1.0.0",
        &[
            (
                "package.json",
                r#"{"name": "pkg", "exports": {".": {"browser": "./browser.d.ts", "node": "./node.d.ts"}}}"#,
            ),
            ("browser.d.ts", "export const value: string;"),
            ("node.d.ts", "export const value: number;"),
        ],
        &[],
    )
}

#[test]
fn typecheck_browser_platform_uses_browser_condition() {
    // Arrange: a browser-only library importing a package with `browser` and `node` exports only.
    let project = conditional_platform_project(
        vec![Platform::Browser],
        "import { value } from 'pkg';\nexport const out: string = value;",
    );

    // Act: check `//app`.
    let result = project.check();

    // Assert: the `browser` export condition resolves.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_node_platform_uses_node_condition() {
    // Arrange: a node-only library importing a package with `browser` and `node` exports only.
    let project = conditional_platform_project(
        vec![Platform::Node],
        "import { value } from 'pkg';\nexport const out: number = value;",
    );

    // Act: check `//app`.
    let result = project.check();

    // Assert: the `node` export condition resolves.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_neutral_platform_skips_browser_and_node_conditions() {
    // Arrange: a neutral library importing a package without a `default` export condition.
    let project = conditional_platform_project(
        vec![Platform::Neutral],
        "import { value } from 'pkg';\nexport const out: unknown = value;",
    );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: neither `browser` nor `node` matches for `neutral`.
    assert!(error.contains("TS2307"), "{error}");
}

#[test]
fn typecheck_multi_platform_checks_every_declared_platform() {
    // Arrange: a library targeting both `browser` and `node` where code only matches `browser`.
    let project = conditional_platform_project(
        vec![Platform::Browser, Platform::Node],
        "import { value } from 'pkg';\nexport const out: string = value;",
    );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: checking the `node` condition catches the mismatch.
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_mode_conditions_checks_both_development_and_production() {
    // Arrange: a package whose `development` and `production` exports disagree on `value`.
    let app = Library {
        id: "//app".into(),
        deps: strings(&[("pkg", "pkg@1.0.0")]),
        platforms: vec![Platform::Browser],
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { value } from 'pkg';\nexport const out: string = value;")],
            app,
        )
        .package(
            "pkg@1.0.0",
            &[
                (
                    "package.json",
                    r#"{"name": "pkg", "exports": {".": {"development": "./dev.d.ts", "production": "./prod.d.ts"}}}"#,
                ),
                ("dev.d.ts", "export const value: string;"),
                ("prod.d.ts", "export const value: number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: checking `production` catches the mismatch even though `development` matches.
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_direct_dep_public_declaration_is_visible() {
    // Arrange: `//ui` explicitly exports an ambient declaration file.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts"), ("./globals", "ui/globals.d.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[("ui/button.ts", BUTTON), ("ui/globals.d.ts", "declare const UI_GLOBAL: number;")],
            ui,
        )
        .library(
            &[("app/main.ts", "export const out: number = UI_GLOBAL;")],
            app(&[("@app/ui", "//ui")]),
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: the direct dependency's public declaration is visible.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_direct_dep_private_declaration_does_not_leak() {
    // Arrange: `//ui` keeps `globals.d.ts` private outside `exports`.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[("ui/button.ts", BUTTON), ("ui/globals.d.ts", "declare const UI_PRIVATE: number;")],
            ui,
        )
        .library(
            &[("app/main.ts", "export const out: number = UI_PRIVATE;")],
            app(&[("@app/ui", "//ui")]),
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: private ambient declarations of direct dependencies are excluded.
    assert!(error.contains("TS2304"), "{error}");
}

#[test]
fn typecheck_transitive_dep_declaration_does_not_leak() {
    // Arrange: `//app` depends on `//mid`, which depends on `//leaf` holding ambient globals.
    let leaf = Library { id: "//leaf".into(), ..Default::default() };
    let mid =
        Library { id: "//mid".into(), deps: strings(&[("leaf", "//leaf")]), ..Default::default() };
    let project = Project::new()
        .library(&[("leaf/globals.d.ts", "declare const LEAF_GLOBAL: number;")], leaf)
        .library(&[("mid/mid.ts", "export const mid = 1;")], mid)
        .library(
            &[("app/main.ts", "export const out: number = LEAF_GLOBAL;")],
            app(&[("mid", "//mid")]),
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: ambient declarations from transitive dependencies do not leak into `//app`.
    assert!(error.contains("TS2304"), "{error}");
}

#[test]
fn typecheck_unrelated_library_declaration_does_not_leak() {
    // Arrange: an unrelated library in the graph defines an ambient global.
    let other = Library { id: "//other".into(), ..Default::default() };
    let project = Project::new()
        .library(&[("other/globals.d.ts", "declare const OTHER_GLOBAL: number;")], other)
        .library(&[("app/main.ts", "export const out: number = OTHER_GLOBAL;")], app(&[]));

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: ambient declarations from unrelated libraries do not leak into `//app`.
    assert!(error.contains("TS2304"), "{error}");
}

#[test]
fn typecheck_associate_private_declaration_is_visible() {
    // Arrange: `//app` lists `//ui` as an associate so it may read `//ui`'s private files.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts")])),
        ..Default::default()
    };
    let mut project = Project::new()
        .library(
            &[("ui/button.ts", BUTTON), ("ui/globals.d.ts", "declare const UI_PRIVATE: number;")],
            ui,
        )
        .library(
            &[("app/main.ts", "export const out: number = UI_PRIVATE;")],
            app(&[("@app/ui", "//ui")]),
        );
    project.spec.associates.push("//ui".into());

    // Act: check `//app`.
    let result = project.check();

    // Assert: associates keep access to their private declarations.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_own_declaration_error_fails() {
    // Arrange: `//app` owns a `.d.ts` file whose interface references an unknown type.
    let project =
        app_project(&[("app/types.d.ts", "export interface Broken { value: MissingType; }")]);

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: errors inside the library's own `.d.ts` files are reported.
    assert!(error.contains("TS2304"), "{error}");
}

#[test]
fn typecheck_dependency_declaration_error_is_ignored() {
    // Arrange: `//ui` has an exported `.d.ts` file with an unknown type, while `//app` is valid.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts"), ("./types", "ui/types.d.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[
                ("ui/button.ts", BUTTON),
                ("ui/types.d.ts", "export interface Broken { value: MissingType; }"),
            ],
            ui,
        )
        .library(
            &[(
                "app/main.ts",
                "import { button } from '@app/ui/button';\nexport const out = button({ label: 'ok' });",
            )],
            app(&[("@app/ui", "//ui")]),
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: errors in dependency `.d.ts` files remain theirs to report.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_reference_path_to_private_library_file_fails() {
    // Arrange: `//app` references a private declaration file inside direct dependency `//ui`.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[("ui/button.ts", BUTTON), ("ui/private.d.ts", "declare const UI_PRIVATE: number;")],
            ui,
        )
        .library(
            &[(
                "app/main.ts",
                "/// <reference path=\"../ui/private.d.ts\" />\nexport const out: number = UI_PRIVATE;",
            )],
            app(&[("@app/ui", "//ui")]),
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: triple-slash path references cannot bypass `GraphResolver` into private files.
    assert!(error.contains("../ui/private.d.ts"), "{error}");
}

#[test]
fn typecheck_reference_path_to_undeclared_npm_slot_fails() {
    // Arrange: `secret@1.0.0` sits in slot 0 without being declared in `//app`'s deps or types.
    let project = Project::new()
        .library(
            &[(
                "app/main.ts",
                "/// <reference path=\"/npm/0/node_modules/secret/index.d.ts\" />\nexport const out: number = SECRET;",
            )],
            app(&[]),
        )
        .package(
            "secret@1.0.0",
            &[
                ("package.json", r#"{"name": "secret", "types": "index.d.ts"}"#),
                ("index.d.ts", "declare const SECRET: number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: undeclared npm slots are not readable through triple-slash path references.
    assert!(error.contains("SECRET") || error.contains("TS6053"), "{error}");
}

#[test]
fn typecheck_reference_path_to_own_and_public_dep_declaration_passes() {
    // Arrange: `//app` references its own `.d.ts` and an exported `.d.ts` from direct dep `//ui`.
    let ui = Library {
        id: "//ui".into(),
        name: "@app/ui".into(),
        exports: Some(strings(&[("./button", "ui/button.ts"), ("./public", "ui/public.d.ts")])),
        ..Default::default()
    };
    let project = Project::new()
        .library(
            &[("ui/button.ts", BUTTON), ("ui/public.d.ts", "declare const UI_PUBLIC: number;")],
            ui,
        )
        .library(
            &[
                ("app/local.d.ts", "declare const APP_LOCAL: number;"),
                (
                    "app/main.ts",
                    "/// <reference path=\"./local.d.ts\" />\n/// <reference path=\"../ui/public.d.ts\" />\nexport const out: [number, number] = [APP_LOCAL, UI_PUBLIC];",
                ),
            ],
            app(&[("@app/ui", "//ui")]),
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: legitimate same-library and public dependency path references continue to pass.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_reference_path_across_npm_slots_fails() {
    // Arrange: `//app` declares `pkg` (slot 0) and `other` (slot 1); `pkg` references slot 1.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import 'pkg';\nexport const out: number = OTHER_GLOBAL;")],
            app(&[("pkg", "pkg@1.0.0"), ("other", "other@1.0.0")]),
        )
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r#"{"name": "pkg", "types": "index.d.ts"}"#),
                (
                    "index.d.ts",
                    "/// <reference path=\"../../../1/node_modules/other/index.d.ts\" />\nexport {};",
                ),
            ],
            &[],
        )
        .package(
            "other@1.0.0",
            &[
                ("package.json", r#"{"name": "other", "types": "index.d.ts"}"#),
                ("index.d.ts", "declare const OTHER_GLOBAL: number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: packages cannot read sibling npm slots via triple-slash path references.
    assert!(error.contains("other/index.d.ts"), "{error}");
}

#[test]
fn typecheck_aliased_untyped_dep_resolves_real_types_package() {
    // Arrange: untyped `ms@2.1.3` is aliased as `ms2`, while types live under `@types/ms`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import ms2 from 'ms2';\nexport const out: string = ms2(10);")],
            app_with_types(&[("ms2", "ms@2.1.3")], &[("@types/ms", "@types/ms@2.1.0")]),
        )
        .package("ms@2.1.3", &[("package.json", r#"{"name": "ms"}"#), ("index.js", "")], &[])
        .package(
            "@types/ms@2.1.0",
            &[
                ("package.json", r#"{"name": "@types/ms", "types": "index.d.ts"}"#),
                ("index.d.ts", "export default function ms(value: number): string;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: fallback `@types/*` lookup checks the target package's real name (`@types/ms`).
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_aliased_types_entry_loads_ambient_globals() {
    // Arrange: `//app` aliases `@types/ms@2.1.0` under `@types/ms2` in `types`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "export const out: number = MS_GLOBAL;")],
            app_with_types(&[], &[("@types/ms2", "@types/ms@2.1.0")]),
        )
        .package(
            "@types/ms@2.1.0",
            &[
                ("package.json", r#"{"name": "@types/ms", "types": "index.d.ts"}"#),
                ("index.d.ts", "declare const MS_GLOBAL: number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: `compilerOptions.types` uses the target package's real name (`ms`).
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_js_module_type_text_uses_string_declaration() {
    // Arrange: `app/note.js` is overridden to `Loader::Text`, so it exports a string.
    let library = Library {
        id: "//app".into(),
        module_types: BTreeMap::from([(".js".into(), Loader::Text)]),
        ..Default::default()
    };
    let project = Project::new().library(
        &[
            ("app/note.js", "not javascript"),
            ("app/main.ts", "import note from './note.js';\nexport const out: string = note;"),
        ],
        library,
    );

    // Act: check `//app`.
    let result = project.check();

    // Assert: the overridden `.js` asset resolves to its synthesized string declaration.
    assert!(result.is_ok(), "{result:?}");
}

fn hash_import_project(app_code: &str) -> Project {
    Project::new()
        .library(&[("app/main.ts", app_code)], app(&[("pkg", "pkg@1.0.0")]))
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r##"{"name": "pkg", "types": "index.d.ts", "imports": {"#d": "dep"}}"##),
                ("index.d.ts", "import type { V } from '#d';\nexport declare const x: V;"),
            ],
            &[("dep", "dep@1.0.0")],
        )
        .package(
            "dep@1.0.0",
            &[
                ("package.json", r#"{"name": "dep", "exports": {".": {"types": "./index.d.ts"}}}"#),
                ("index.d.ts", "export type V = number;"),
            ],
            &[],
        )
}

#[test]
fn typecheck_package_hash_import_to_declared_dep_reports_type_mismatch() {
    // Arrange: `pkg` re-exports a `number` type from declared dep `dep` through `#d`.
    let project = hash_import_project("import { x } from 'pkg';\nexport const s: string = x;");

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: `x` stays `number` instead of degrading to `any`.
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_package_hash_import_to_declared_dep_passes_when_matching() {
    // Arrange: `//app` consumes `x` as `number`, matching `dep`'s exported type.
    let project = hash_import_project("import { x } from 'pkg';\nexport const n: number = x;");

    // Act: check `//app`.
    let result = project.check();

    // Assert: checking succeeds.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_package_hash_import_respects_conditions_and_dep_exports() {
    // Arrange: `#d` branches on `browser`/`node` into distinct exported subpaths of `dep`.
    let project = |platforms: Vec<Platform>| {
        let library =
            Library { id: "//app".into(), deps: strings(&[("pkg", "pkg@1.0.0")]), platforms, ..Default::default() };
        Project::new()
            .library(&[("app/main.ts", "import { x } from 'pkg';\nexport const s: string = x;")], library)
            .package(
                "pkg@1.0.0",
                &[
                    (
                        "package.json",
                        r##"{"name": "pkg", "types": "index.d.ts", "imports": {"#d": {"browser": "dep/browser", "node": "dep/node"}}}"##,
                    ),
                    ("index.d.ts", "import type { V } from '#d';\nexport declare const x: V;"),
                ],
                &[("dep", "dep@1.0.0")],
            )
            .package(
                "dep@1.0.0",
                &[
                    (
                        "package.json",
                        r#"{"name": "dep", "exports": {"./browser": "./browser.d.ts", "./node": "./node.d.ts"}}"#,
                    ),
                    ("browser.d.ts", "export type V = string;"),
                    ("node.d.ts", "export type V = number;"),
                ],
                &[],
            )
    };

    // Act: check browser-only and multi-platform libraries.
    let browser = project(vec![Platform::Browser]).check();
    let multi = project(vec![Platform::Browser, Platform::Node]).check_error();

    // Assert: browser matches `string`, while node catches the `number` mismatch.
    assert!(browser.is_ok(), "{browser:?}");
    assert!(multi.contains("TS2322"), "{multi}");
}

#[test]
fn typecheck_package_hash_import_scoped_alias_and_fallback_resolves() {
    // Arrange: `#d` falls back from an undeclared package to a scoped alias for `dep`.
    let project = Project::new()
        .library(&[("app/main.ts", "import { x } from 'pkg';\nexport const s: string = x;")], app(&[("pkg", "pkg@1.0.0")]))
        .package(
            "pkg@1.0.0",
            &[
                (
                    "package.json",
                    r##"{"name": "pkg", "types": "index.d.ts", "imports": {"#d": ["missing", "@scope/alias"]}}"##,
                ),
                ("index.d.ts", "import type { V } from '#d';\nexport declare const x: V;"),
            ],
            &[("@scope/alias", "dep@1.0.0")],
        )
        .package(
            "dep@1.0.0",
            &[
                ("package.json", r#"{"name": "dep", "exports": "./index.d.ts"}"#),
                ("index.d.ts", "export type V = number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: the fallback resolves the aliased scoped dependency and flags the mismatch.
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_package_hash_import_switches_to_target_dep_scope() {
    // Arrange: `pkg` imports `dep` via `#d`, and `dep` imports `subdep` (not declared by `pkg`).
    let project = Project::new()
        .library(&[("app/main.ts", "import { x } from 'pkg';\nexport const s: string = x;")], app(&[("pkg", "pkg@1.0.0")]))
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r##"{"name": "pkg", "types": "index.d.ts", "imports": {"#d": "dep"}}"##),
                ("index.d.ts", "import type { V } from '#d';\nexport declare const x: V;"),
            ],
            &[("dep", "dep@1.0.0")],
        )
        .package(
            "dep@1.0.0",
            &[
                ("package.json", r#"{"name": "dep", "exports": "./index.d.ts"}"#),
                ("index.d.ts", "export type { V } from 'subdep';"),
            ],
            &[("subdep", "subdep@1.0.0")],
        )
        .package(
            "subdep@1.0.0",
            &[
                ("package.json", r#"{"name": "subdep", "exports": "./index.d.ts"}"#),
                ("index.d.ts", "export type V = number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let error = project.check_error();

    // Assert: `dep` resolves `subdep` in its own slot after `realpath` canonicalization.
    assert!(error.contains("TS2322"), "{error}");
}

#[test]
fn typecheck_package_hash_import_to_undeclared_dep_does_not_leak() {
    // Arrange: `//app` declares both `pkg` and `other`, while `pkg` does not declare `other`.
    let project = Project::new()
        .library(
            &[("app/main.ts", "import { x } from 'pkg';\nexport const s: string = x;")],
            app(&[("pkg", "pkg@1.0.0"), ("other", "other@1.0.0")]),
        )
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r##"{"name": "pkg", "types": "index.d.ts", "imports": {"#d": "other"}}"##),
                ("index.d.ts", "import type { V } from '#d';\nexport declare const x: V;"),
            ],
            &[],
        )
        .package(
            "other@1.0.0",
            &[
                ("package.json", r#"{"name": "other", "exports": "./index.d.ts"}"#),
                ("index.d.ts", "export type V = number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: `other`'s `number` type does not leak through `#d` into `pkg`.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_package_hash_import_respects_dep_exports_boundary() {
    // Arrange: `dep` exports only `.`, and `pkg` points `#d` at `dep/secret.d.ts`.
    let project = Project::new()
        .library(&[("app/main.ts", "import { x } from 'pkg';\nexport const s: string = x;")], app(&[("pkg", "pkg@1.0.0")]))
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r##"{"name": "pkg", "types": "index.d.ts", "imports": {"#d": "dep/secret.d.ts"}}"##),
                ("index.d.ts", "import type { V } from '#d';\nexport declare const x: V;"),
            ],
            &[("dep", "dep@1.0.0")],
        )
        .package(
            "dep@1.0.0",
            &[
                ("package.json", r#"{"name": "dep", "exports": {".": "./index.d.ts"}}"#),
                ("index.d.ts", "export type V = string;"),
                ("secret.d.ts", "export type V = number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: `dep`'s unexported `secret.d.ts` does not resolve through `#d`.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_package_relative_import_into_mounted_dep_does_not_leak() {
    // Arrange: `pkg` declares `dep`, then tries a relative import into `../dep/index.d.ts`.
    let project = Project::new()
        .library(&[("app/main.ts", "import { x } from 'pkg';\nexport const s: string = x;")], app(&[("pkg", "pkg@1.0.0")]))
        .package(
            "pkg@1.0.0",
            &[
                ("package.json", r#"{"name": "pkg", "types": "index.d.ts"}"#),
                ("index.d.ts", "import type { V } from '../dep/index.d.ts';\nexport declare const x: V;"),
            ],
            &[("dep", "dep@1.0.0")],
        )
        .package(
            "dep@1.0.0",
            &[
                ("package.json", r#"{"name": "dep", "exports": "./index.d.ts"}"#),
                ("index.d.ts", "export type V = number;"),
            ],
            &[],
        );

    // Act: check `//app`.
    let result = project.check();

    // Assert: mounting `dep` for `#imports` does not allow relative traversal into it.
    assert!(result.is_ok(), "{result:?}");
}
