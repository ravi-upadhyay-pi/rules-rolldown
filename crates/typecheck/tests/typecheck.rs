//! Type checks with the real compiler.

use anyhow::Result;
use library_graph::manifest::{Library, NpmPackage, TypecheckSpec, write_file};
use rolldown_typecheck::typecheck;
use serde_json::Map;
use std::collections::BTreeMap;
use std::env;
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

#[test]
fn typecheck_allow_importing_ts_extensions_false_accepts_bare_exports() {
    // Arrange: bare library and `NpmPackage.exports` imports pointing at `.ts` files with
    // `allowImportingTsExtensions: false`.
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
    project.spec.options.insert("allowImportingTsExtensions".into(), false.into());

    // Act: check the app.
    let result = project.check();

    // Assert: neither rewritten bare import triggers a panic or TS5097.
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn typecheck_rewrite_relative_import_extensions_accepts_bare_exports() {
    // Arrange: bare library and `NpmPackage.exports` imports with
    // `rewriteRelativeImportExtensions: true`.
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
    project.spec.options.insert("rewriteRelativeImportExtensions".into(), true.into());

    // Act: check the app.
    let result = project.check();

    // Assert: no bogus TS2877 error is emitted on bare imports.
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
