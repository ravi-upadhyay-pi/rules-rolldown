//! npm packages resolve the way Node and browser bundlers do, without `node_modules`.

use rules_rolldown::manifest::Mode;
use serde_json::json;
use std::os::unix::fs::symlink;
use test_support::{Form, Project, output};

/// Packages shaped like the real `react` and `react-dom`: CommonJS, split by `NODE_ENV`, with the
/// renderer handing hooks to components through state inside the shared `react` module.
fn react_project() -> Project {
    Project::new()
        .package("react@19.0.0", &[
            ("package.json", r#"{"name": "react", "version": "19.0.0", "main": "index.js", "exports": {".": {"react-server": "./react.react-server.js", "default": "./index.js"}, "./jsx-runtime": "./jsx-runtime.js", "./jsx-dev-runtime": "./jsx-dev-runtime.js", "./package.json": "./package.json"}}"#),
            ("index.js", "'use strict';\nif (process.env.NODE_ENV === 'production') { module.exports = require('./cjs/react.production.js'); } else { module.exports = require('./cjs/react.development.js'); }"),
            ("cjs/react.production.js", "'use strict';\nvar internals = { H: null };\nexports.__internals = internals;\nexports.useState = function (value) { return internals.H.useState(value); };\nexports.version = 'production';"),
            ("cjs/react.development.js", "'use strict';\nvar internals = { H: null };\nexports.__internals = internals;\nexports.useState = function (value) { return internals.H.useState(value); };\nexports.version = 'development';"),
            ("jsx-runtime.js", "exports.jsx = exports.jsxs = function (type, props) { return { type: type, props: props }; };"),
            ("jsx-dev-runtime.js", "exports.jsxDEV = function (type, props) { return { type: type, props: props }; };"),
        ], json!({}))
        .package("scheduler@0.25.0", &[
            ("package.json", r#"{"name": "scheduler", "version": "0.25.0"}"#),
            ("index.js", "exports.run = function (task) { return task(); };"),
        ], json!({}))
        .package("react-dom@19.0.0", &[
            ("package.json", r#"{"name": "react-dom", "version": "19.0.0", "peerDependencies": {"react": "^19.0.0"}, "exports": {".": "./index.js", "./client": {"react-server": "./error.js", "default": "./client.js"}}}"#),
            ("index.js", "module.exports = {};"),
            ("client.js", "'use strict';\nif (process.env.NODE_ENV === 'production') { module.exports = require('./cjs/client.production.js'); } else { module.exports = require('./cjs/client.development.js'); }"),
            ("cjs/client.production.js", "module.exports = require('./renderer.js')('production');"),
            ("cjs/client.development.js", "module.exports = require('./renderer.js')('development');"),
            ("cjs/renderer.js", "var React = require('react');\nvar Scheduler = require('scheduler');\nfunction show(node) {\n  if (Array.isArray(node)) return node.map(show).join('');\n  if (node === null || typeof node !== 'object') return String(node);\n  if (typeof node.type === 'function') return show(node.type(node.props));\n  return '<' + node.type + '>' + show(node.props.children) + '</' + node.type + '>';\n}\nmodule.exports = function (build) {\n  return { createRoot: function (target) { return { render: function (node) {\n    React.__internals.H = { useState: function (value) { return [value]; } };\n    target.write(Scheduler.run(function () { return build + ' ' + show(node); }));\n  } }; } };\n};"),
        ], json!({"react": "react@19.0.0", "scheduler": "scheduler@0.25.0"}))
        .library("//ui", &[("ui/counter.tsx", "import { useState } from 'react';\nexport function Counter({ start }: { start: number }) { const [count] = useState(start); return <b>{count}</b>; }")], json!({"name": "@app/ui", "deps": {"react": "react@19.0.0"}}))
        .library("//app", &[("app/main.tsx", "import * as React from 'react';\nimport { createRoot } from 'react-dom/client';\nimport { Counter } from '@app/ui';\ncreateRoot({ write: log }).render(<p>count <Counter start={3} /> {React.version}</p>);")], json!({"deps": {"react": "react@19.0.0", "react-dom": "react-dom@19.0.0", "@app/ui": "//ui"}}))
}

#[test]
fn link_react_shares_one_copy_and_follows_mode() {
    // Arrange: an app and a library that both use hooks.
    let project = react_project();

    // Act: run every form in both modes.
    let [development, production] = Mode::ALL.map(|mode| project.run(mode));

    // Assert: hooks reached the renderer's state, and each mode loaded its own React build.
    assert_eq!(development, ["development <p>count <b>3</b> development</p>"]);
    assert_eq!(production, ["production <p>count <b>3</b> production</p>"]);
}

#[test]
fn link_two_versions_stay_separate() {
    // Arrange: `a` needs helper 1 and `b` needs helper 2.
    let helper = |version: &str| {
        let manifest =
            format!(r#"{{"name": "helper", "version": "{version}", "main": "lib/index"}}"#);
        (manifest, format!("module.exports = 'helper {version}';"))
    };
    let (manifest1, code1) = helper("1.0.0");
    let (manifest2, code2) = helper("2.0.0");
    let project = Project::new()
        .package(
            "helper@1.0.0",
            &[("package.json", &manifest1), ("lib/index.js", &code1)],
            json!({}),
        )
        .package(
            "helper@2.0.0",
            &[("package.json", &manifest2), ("lib/index.js", &code2)],
            json!({}),
        )
        .package(
            "a@1.0.0",
            &[
                ("package.json", r#"{"name": "a", "module": "a.mjs"}"#),
                ("a.mjs", "export { default } from 'helper';"),
            ],
            json!({"helper": "helper@1.0.0"}),
        )
        .package(
            "b@1.0.0",
            &[
                ("package.json", r#"{"name": "b", "type": "module", "exports": "./b.js"}"#),
                ("b.js", "export { default } from 'helper';"),
            ],
            json!({"helper": "helper@2.0.0"}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import a from 'a';\nimport b from 'b';\nlog(`${a}, ${b}`);")],
            json!({"deps": {"a": "a@1.0.0", "b": "b@1.0.0"}}),
        );

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: each package got its own version.
    assert_eq!(logs, ["helper 1.0.0, helper 2.0.0"]);
}

/// One package offering a different file for each condition.
fn conditional_project(platform: &str) -> Project {
    Project::new()
        .package("pkg@1.0.0", &[
            ("package.json", r##"{"name": "pkg", "type": "module", "imports": {"#env": {"node": "./env-node.js", "default": "./env-browser.js"}}, "exports": {".": {"import": "./esm.js", "require": "./cjs.cjs"}, "./features/*": "./src/*.js", "./features/internal": null}}"##),
            ("esm.js", "import env from '#env';\nexport default 'esm ' + env;"),
            ("cjs.cjs", "module.exports = 'cjs';"),
            ("env-node.js", "export default 'node';"),
            ("env-browser.js", "export default 'browser';"),
            ("src/fast.js", "export default 'fast';"),
            ("src/internal.js", "export default 'internal';"),
        ], json!({}))
        .package("old@1.0.0", &[("package.json", r#"{"name": "old"}"#), ("index.js", "module.exports = require('pkg');")], json!({"pkg": "pkg@1.0.0"}))
        .library("//app", &[("app/main.ts", "import esm from 'pkg';\nimport fast from 'pkg/features/fast';\nimport old from 'old';\nlog(`${esm}, ${fast}, ${old}`);")], json!({"deps": {"pkg": "pkg@1.0.0", "old": "old@1.0.0"}}))
        .bundle(json!({"platform": platform}))
}

#[test]
fn link_package_exports_follow_platform_and_import_kind() {
    // Arrange: the same app for both platforms.
    let projects = ["browser", "node"].map(conditional_project);

    // Act: run every form.
    let logs = projects.map(|project| project.run(Mode::Production));

    // Assert: `#imports`, wildcards, and `import` versus `require` all picked the right file.
    assert_eq!(logs, [["esm browser, fast, cjs"], ["esm node, fast, cjs"]]);
}

#[test]
fn link_package_private_subpath_fails() {
    // Arrange: an import that `exports` blocks.
    let project = conditional_project("browser");
    project.write(&[("app/main.ts", "import 'pkg/features/internal';")]);

    // Act: link.
    let error = project.link_error();

    // Assert: the blocked subpath is named.
    assert!(error.contains("pkg/features/internal"), "{error}");
}

#[test]
fn link_browser_field_replaces_files_and_builtins() {
    // Arrange: a package that swaps a file and disables `fs` in browsers.
    let project = Project::new()
        .package("pkg@1.0.0", &[
            ("package.json", r#"{"name": "pkg", "main": "index.js", "browser": {"./io.js": "./io-browser.js", "fs": false}}"#),
            ("index.js", "module.exports = require('./io.js') + ' ' + Object.keys(require('fs')).length;"),
            ("io.js", "module.exports = 'node io';"),
            ("io-browser.js", "module.exports = 'browser io';"),
        ], json!({}))
        .library("//app", &[("app/main.ts", "import value from 'pkg';\nlog(value);")], json!({"deps": {"pkg": "pkg@1.0.0"}}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the browser file ran and `fs` was empty.
    assert_eq!(logs, ["browser io 0"]);
}

#[test]
fn link_optional_require_falls_back() {
    // Arrange: a package probing for an optional dependency that is not installed.
    let project = Project::new()
        .package("pkg@1.0.0", &[
            ("package.json", r#"{"name": "pkg"}"#),
            ("index.js", "var found = 'fallback';\ntry { found = require('not-installed'); } catch (error) {}\nmodule.exports = found;"),
        ], json!({}))
        .library("//app", &[("app/main.ts", "import value from 'pkg';\nlog(value);")], json!({"deps": {"pkg": "pkg@1.0.0"}}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the package handled the missing dependency.
    assert_eq!(logs, ["fallback"]);
}

#[test]
fn link_undeclared_package_import_fails() {
    // Arrange: a package importing something it does not declare.
    let project = Project::new()
        .package(
            "pkg@1.0.0",
            &[("package.json", r#"{"name": "pkg"}"#), ("index.js", "import 'undeclared';")],
            json!({}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import 'pkg';")],
            json!({"deps": {"pkg": "pkg@1.0.0"}}),
        );

    // Act: link.
    let error = project.link_error();

    // Assert: the missing package is named instead of silently becoming external.
    assert!(error.contains("undeclared"), "{error}");
}

#[test]
fn link_package_side_effects_flag_drops_unused_files() {
    // Arrange: a package allowing only its CSS to run on import.
    let project = Project::new()
        .package("pkg@1.0.0", &[
            ("package.json", r#"{"name": "pkg", "type": "module", "main": "index.js", "sideEffects": ["*.css"]}"#),
            ("index.js", "import './base.css';\nexport { used } from './used.js';\nexport { unused } from './unused.js';"),
            ("base.css", ".base { color: red; }"),
            ("used.js", "export const used = 'used';"),
            ("unused.js", "log('unused loaded');\nexport const unused = 1;"),
        ], json!({}))
        .library("//app", &[("app/main.ts", "import { used } from 'pkg';\nlog(used);")], json!({"deps": {"pkg": "pkg@1.0.0"}}));

    // Act: run every form and link the stylesheet.
    let logs = project.run(Mode::Production);
    let css = output(&project.link(Form::Raw, Mode::Production).unwrap(), "app.css");

    // Assert: the unused module is gone and the CSS is kept.
    assert_eq!(logs, ["used"]);
    assert!(css.contains(".base"), "{css}");
}

#[test]
fn link_symlinked_package_keeps_side_effects_flag() {
    // Arrange: a package whose files are symlinks to unrelated paths, as in a build sandbox.
    let project = Project::new()
        .package(
            "pkg@1.0.0",
            &[
                (
                    "index.js",
                    "export { used } from './used.js';\nexport { unused } from './unused.js';",
                ),
                ("used.js", "export const used = 'used';"),
                ("unused.js", "log('unused loaded');\nexport const unused = 1;"),
            ],
            json!({}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import { used } from 'pkg';\nlog(used);")],
            json!({"deps": {"pkg": "pkg@1.0.0"}}),
        );
    project.write(&[(
        "elsewhere/manifest",
        r#"{"name": "pkg", "type": "module", "main": "index.js", "sideEffects": ["effects/*.js"]}"#,
    )]);
    symlink(
        project.root().join("elsewhere/manifest"),
        project.root().join("npm/pkg@1.0.0/package.json"),
    )
    .unwrap();

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: patterns were matched against the package, not the symlink's target.
    assert_eq!(logs, ["used"]);
}

#[test]
fn link_repository_with_typescript_sources_uses_exports_override() {
    // Arrange: a checked-out repository whose `package.json` points at a `dist/` it has not built.
    let mut project = Project::new()
        .package(
            "repo@1.0.0",
            &[
                ("package.json", r#"{"name": "repo", "main": "dist/index.js"}"#),
                (
                    "src/index.ts",
                    "import { value } from './value.js';\nexport default value as string;",
                ),
                ("src/value.ts", "export const value: string = 'from src';"),
            ],
            json!({}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import value from 'repo';\nlog(value);")],
            json!({"deps": {"repo": "repo@1.0.0"}}),
        );
    project.packages[0]["exports"] = json!({".": "src/index.ts"});

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the TypeScript source was used directly.
    assert_eq!(logs, ["from src"]);
}

#[test]
fn link_two_copies_of_peer_fails() {
    // Arrange: `react-dom` uses one `react` while the app imports another.
    let mut project = react_project().package(
        "react@18.0.0",
        &[("package.json", r#"{"name": "react"}"#), ("index.js", "exports.version = 'old';")],
        json!({}),
    );
    project.libraries.iter_mut().find(|library| library["id"] == "//app").unwrap()["deps"]["react"] =
        json!("react@18.0.0");
    project.write(&[("app/main.tsx", "import { version } from 'react';\nimport { createRoot } from 'react-dom/client';\nlog(version + createRoot);")]);

    // Act: link.
    let error = project.link_error();

    // Assert: both copies are named.
    assert!(
        error
            .contains("needs a single `react`, but the bundle loads react@19.0.0 and react@18.0.0"),
        "{error}"
    );
}

#[test]
fn link_nested_subpackage_imports_parent_package_by_name() {
    // Arrange: an npm package whose subpath has its own `package.json` and imports the parent by name.
    let project = Project::new()
        .package(
            "widget@1.0.0",
            &[
                (
                    "package.json",
                    r#"{
                        "name": "widget",
                        "type": "module",
                        "exports": {
                            ".": "./dist/core.js",
                            "./web": "./web/dist/web.js"
                        }
                    }"#,
                ),
                ("dist/core.js", "export const core = 'core-ok';"),
                ("web/package.json", r#"{"type": "module"}"#),
                (
                    "web/dist/web.js",
                    "import { core } from 'widget'; export const web = core + '+web';",
                ),
            ],
            json!({}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import { web } from 'widget/web'; log(web);")],
            json!({"deps": {"widget": "widget@1.0.0"}}),
        );

    // Act: run in production mode.
    let output = project.run(Mode::Production);

    // Assert: the nested subpath resolved its self-reference to the parent package.
    assert_eq!(output, ["core-ok+web"]);
}

#[test]
fn link_package_entry_uses_its_main_export() {
    // Arrange: a bundle that starts at a package instead of a library.
    let project = Project::new()
        .package(
            "tool@1.0.0",
            &[
                ("package.json", r#"{"name": "tool", "main": "tool.js"}"#),
                ("tool.js", "log('ran');"),
            ],
            json!({}),
        )
        .bundle(json!({"entries": {"app": {"library": "tool@1.0.0", "path": null}}}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the package's own `main` was the entry.
    assert_eq!(logs, ["ran"]);
}

#[test]
fn link_unused_package_is_not_read() {
    // Arrange: an app that never imports a package whose `package.json` is malformed.
    let project = Project::new()
        .package("broken@1.0.0", &[("package.json", "{")], json!({}))
        .library("//app", &[("app/main.ts", "log('ran');")], json!({}));

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the malformed file did not matter.
    assert_eq!(logs, ["ran"]);
}

#[test]
fn link_package_with_empty_name_uses_its_exports_by_path() {
    // Arrange: a package with `exports` and an empty name, which cannot refer to itself.
    let project = Project::new()
        .package(
            "nameless@1.0.0",
            &[
                ("package.json", r#"{"name": "", "main": "index.js", "exports": "./index.js"}"#),
                ("index.js", "module.exports = 'found';"),
            ],
            json!({}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import value from 'nameless';\nlog(value);")],
            json!({"deps": {"nameless": "nameless@1.0.0"}}),
        );

    // Act: run every form.
    let logs = project.run(Mode::Production);

    // Assert: the package was found through `main`.
    assert_eq!(logs, ["found"]);
}
