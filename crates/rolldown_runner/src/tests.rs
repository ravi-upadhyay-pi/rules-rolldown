// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

#![allow(non_snake_case)]

use crate::bundle::{bundle_to_output_in_cwd, BundleSettings};
use crate::dev::{run_dev, DevArgs};
use crate::manifest::{FileEntry, OxcManifest, PluginInstanceSpec, ScopeSpec};
use crate::npm_fetch::{run_npm_fetch, NpmFetchArgs};
use crate::registry::PluginRegistry;
use crate::scope_jsx_plugin::prepend_inline_pragma;
use crate::synthesize::render_synthesized_main;
use crate::test_runner::{run_test, TestArgs};
use oxc_banner_plugin::OxcBannerPlugin;
use oxc_define_plugin::OxcDefinePlugin;
use rolldown_plugin_html::HtmlPlugin;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use tempfile::tempdir;
use tokio::runtime::Builder;

fn full_registry() -> PluginRegistry {
    let mut reg = PluginRegistry::new();
    reg.register::<OxcBannerPlugin>("oxc_banner_plugin::OxcBannerPlugin")
        .unwrap();
    reg.register::<OxcDefinePlugin>("oxc_define_plugin::OxcDefinePlugin")
        .unwrap();
    reg.register::<HtmlPlugin>("rolldown_plugin_html::HtmlPlugin")
        .unwrap();
    reg
}

#[test]
fn bundle_multiExportPrebundleThenAppWithHtmlAndScopedPlugins_succeedsEndToEnd() {
    let dir = tempdir().unwrap();
    for (rel, body) in [
        (
            "npm/react.js",
            "export function createElement(tag, props, child) { return { tag, props, child }; }\nexport function render(node) { return `<${node.tag}>${node.child}</${node.tag}>`; }\n",
        ),
        (
            "shared/format.ts",
            "export function formatGreeting(name: string): string { return `Hello, ${name}!`; }\n",
        ),
        (
            "ui/internal.ts",
            "export const SHARED_PREFIX: string = 'UI_INTERNAL';\n",
        ),
        (
            "ui/button.ts",
            "import { createElement } from 'react';\nimport { formatGreeting } from '../shared/format';\nimport { SHARED_PREFIX } from './internal';\ndeclare const __DEV__: boolean;\nexport function GreetingButton(name: string) {\n  const mode = __DEV__ ? 'dev' : 'prod';\n  return createElement('button', { mode, prefix: SHARED_PREFIX }, formatGreeting(name));\n}\n",
        ),
        (
            "ui/badge.ts",
            "import { SHARED_PREFIX } from './internal';\nexport function Badge(label: string): string { return `${SHARED_PREFIX}:${label}`; }\n",
        ),
        (
            "app/main.ts",
            "import { render } from 'react';\nimport { GreetingButton } from '@app/ui';\nimport { Badge } from '@app/ui/badge';\nexport function mountApp(): string {\n  return render(GreetingButton(Badge('rules-rolldown')));\n}\nconsole.log(mountApp());\n",
        ),
    ] {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    let rt = Builder::new_current_thread().enable_all().build().unwrap();
    let reg = full_registry();

    // Step 1: Prebundle `@app/ui` with two exports (`.` and `./badge`) sharing `ui/internal.ts`.
    let ui_mf = OxcManifest {
        label: "//examples/basic_app:ui".into(),
        package_name: "".into(),
        exports: BTreeMap::from([
            (".".into(), "ui/button.ts".into()),
            ("./badge".into(), "ui/badge.ts".into()),
        ]),
        files: ["ui/button.ts", "ui/badge.ts", "ui/internal.ts"]
            .into_iter()
            .map(|p| FileEntry {
                short_path: p.into(),
                exec_path: p.into(),
                ..Default::default()
            })
            .collect(),
        scopes: vec![ScopeSpec {
            label: "//examples/basic_app:ui".into(),
            srcs: vec![
                "ui/button.ts".into(),
                "ui/badge.ts".into(),
                "ui/internal.ts".into(),
            ],
            plugins: vec![PluginInstanceSpec {
                plugin: "oxc_define_plugin::OxcDefinePlugin".into(),
                options: json!({"mode": "prod"}),
                track_usage: true,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let ui_mf_path = dir.path().join("ui_manifest.json");
    fs::write(&ui_mf_path, serde_json::to_string(&ui_mf).unwrap()).unwrap();
    let ui_out_dir = dir.path().join("ui_prebundle");
    let lib_settings = BundleSettings {
        format: "esm".into(),
        external_deps: true,
        dir_output: true,
        chunks: true,
        build_mode: "lib".into(),
        ..Default::default()
    };
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &ui_mf_path,
        &ui_out_dir,
        &lib_settings,
        &reg,
    ))
    .unwrap();

    let button_mjs = fs::read_to_string(ui_out_dir.join("ui/button.mjs")).unwrap();
    let badge_mjs = fs::read_to_string(ui_out_dir.join("ui/badge.mjs")).unwrap();
    assert!(
        button_mjs.contains("\"react\""),
        "react must stay external in ui prebundle:\n{button_mjs}"
    );
    assert!(
        button_mjs.contains("shared/format"),
        "upstream shared dep must stay external in ui prebundle:\n{button_mjs}"
    );
    assert!(
        !button_mjs.contains("__DEV__"),
        "scoped oxc_define_plugin must replace __DEV__:\n{button_mjs}"
    );
    assert!(
        badge_mjs.contains("chunk-"),
        "shared internal helper must be split into shared chunk:\n{badge_mjs}"
    );

    // Step 2: Bundle app linking prebundled `@app/ui` + raw `shared` + `react` + HTML & Banner plugins.
    let app_mf = OxcManifest {
        label: "//examples/basic_app:app".into(),
        entry: "app/main.ts".into(),
        root_libs: vec!["//examples/basic_app:app_entry".into()],
        files: vec![
            FileEntry {
                short_path: "app/main.ts".into(),
                exec_path: "app/main.ts".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "shared/format.ts".into(),
                exec_path: "shared/format.ts".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "npm/react.js".into(),
                exec_path: "npm/react.js".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "ui/button.ts".into(),
                exec_path: "ui_prebundle/ui/button.mjs".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "ui/badge.ts".into(),
                exec_path: "ui_prebundle/ui/badge.mjs".into(),
                ..Default::default()
            },
        ],
        dirs: vec![FileEntry {
            short_path: "ui_prebundle".into(),
            exec_path: "ui_prebundle".into(),
            ..Default::default()
        }],
        bundle_plugins: vec![
            PluginInstanceSpec {
                plugin: "oxc_banner_plugin::OxcBannerPlugin".into(),
                options: json!({"banner": "// Custom Rules-Rolldown Banner"}),
                track_usage: true,
            },
            PluginInstanceSpec {
                plugin: "rolldown_plugin_html::HtmlPlugin".into(),
                options: json!({"title": "Basic App"}),
                track_usage: true,
            },
        ],
        scopes: vec![
            ScopeSpec {
                label: "//examples/basic_app:react".into(),
                module_name: Some("react".into()),
                exports: BTreeMap::from([(".".into(), "npm/react.js".into())]),
                srcs: vec!["npm/react.js".into()],
                ..Default::default()
            },
            ScopeSpec {
                label: "//examples/basic_app:shared".into(),
                srcs: vec!["shared/format.ts".into()],
                ..Default::default()
            },
            ScopeSpec {
                label: "//examples/basic_app:ui".into(),
                prebundled: true,
                module_name: Some("@app/ui".into()),
                exports: BTreeMap::from([
                    (".".into(), "ui/button.ts".into()),
                    ("./badge".into(), "ui/badge.ts".into()),
                ]),
                prebundle_dirs: vec!["ui_prebundle".into()],
                prebundle_files: vec!["ui/button.ts".into(), "ui/badge.ts".into()],
                direct_deps: Some(vec![
                    "//examples/basic_app:react".into(),
                    "//examples/basic_app:shared".into(),
                ]),
                ..Default::default()
            },
            ScopeSpec {
                label: "//examples/basic_app:app_entry".into(),
                srcs: vec!["app/main.ts".into()],
                direct_deps: Some(vec![
                    "//examples/basic_app:react".into(),
                    "//examples/basic_app:ui".into(),
                ]),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let app_mf_path = dir.path().join("app_manifest.json");
    fs::write(&app_mf_path, serde_json::to_string(&app_mf).unwrap()).unwrap();
    let app_out_dir = dir.path().join("app_rolldown_bundle");
    let app_settings = BundleSettings {
        format: "esm".into(),
        dir_output: true,
        build_mode: "bundle".into(),
        ..Default::default()
    };
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &app_mf_path,
        &app_out_dir,
        &app_settings,
        &reg,
    ))
    .unwrap();

    let app_mjs = fs::read_to_string(app_out_dir.join("app.mjs")).unwrap();
    let index_html = fs::read_to_string(app_out_dir.join("index.html")).unwrap();
    assert!(
        app_mjs.starts_with("// Custom Rules-Rolldown Banner\n"),
        "expected banner plugin output:\n{app_mjs}"
    );
    assert!(app_mjs.contains("UI_INTERNAL"));
    assert!(app_mjs.contains("Hello, "));
    assert!(app_mjs.contains("rules-rolldown"));
    assert!(index_html.contains("<title>Basic App</title>"));
    assert!(index_html.contains("<script type=\"module\" src=\"./app.mjs\"></script>"));
}

#[test]
fn scopedPlugin_allowlistIsolationAndUnusedPluginTracking_enforcesBoth() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("a.ts"),
        "declare const __DEV__: boolean; export const A = __DEV__;\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("b.ts"),
        "export const B = typeof __DEV__;\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("main.ts"),
        "import { A } from './a'; import { B } from './b'; console.log(A, B);\n",
    )
    .unwrap();

    let rt = Builder::new_current_thread().enable_all().build().unwrap();
    let reg = full_registry();

    // Plugin attached to `a` transforms `a.ts` only and does NOT touch `b.ts`.
    let mf = OxcManifest {
        label: "//test:scoped".into(),
        entry: "main.ts".into(),
        files: ["main.ts", "a.ts", "b.ts"]
            .into_iter()
            .map(|p| FileEntry {
                short_path: p.into(),
                exec_path: p.into(),
                ..Default::default()
            })
            .collect(),
        scopes: vec![
            ScopeSpec {
                label: "//test:a".into(),
                srcs: vec!["a.ts".into()],
                plugins: vec![PluginInstanceSpec {
                    plugin: "oxc_define_plugin::OxcDefinePlugin".into(),
                    options: json!({"mode": "dev"}),
                    track_usage: true,
                }],
                ..Default::default()
            },
            ScopeSpec {
                label: "//test:b".into(),
                srcs: vec!["b.ts".into()],
                ..Default::default()
            },
            ScopeSpec {
                label: "//test:main".into(),
                srcs: vec!["main.ts".into()],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mf_path = dir.path().join("scoped.json");
    fs::write(&mf_path, serde_json::to_string(&mf).unwrap()).unwrap();
    let out_js = dir.path().join("out.mjs");
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &mf_path,
        &out_js,
        &BundleSettings::default(),
        &reg,
    ))
    .unwrap();

    let js = fs::read_to_string(&out_js).unwrap();
    assert!(
        js.contains("console.log(true, B)"),
        "expected A constant-folded to true:\n{js}"
    );
    assert!(
        js.contains("typeof __DEV__"),
        "b.ts must not be touched by a's scoped plugin:\n{js}"
    );

    // Unused plugin on `b` (no `__DEV__` or `__MODE__` match) fails fast when track_usage = true.
    let unused_mf = OxcManifest {
        scopes: vec![
            ScopeSpec {
                label: "//test:b".into(),
                srcs: vec!["b.ts".into()],
                plugins: vec![PluginInstanceSpec {
                    plugin: "oxc_define_plugin::OxcDefinePlugin".into(),
                    options: json!({"defines": {"__NEVER_PRESENT__": "1"}}),
                    track_usage: true,
                }],
                ..Default::default()
            },
            ScopeSpec {
                label: "//test:main".into(),
                srcs: vec!["main.ts".into()],
                ..Default::default()
            },
            ScopeSpec {
                label: "//test:a".into(),
                srcs: vec!["a.ts".into()],
                ..Default::default()
            },
        ],
        ..mf
    };
    // Write b.ts without __DEV__ so define plugin returns None (0 hits).
    fs::write(dir.path().join("b.ts"), "export const B = 'plain';\n").unwrap();
    let unused_path = dir.path().join("unused.json");
    fs::write(&unused_path, serde_json::to_string(&unused_mf).unwrap()).unwrap();
    let err = rt
        .block_on(bundle_to_output_in_cwd(
            dir.path(),
            &unused_path,
            &dir.path().join("unused.mjs"),
            &BundleSettings::default(),
            &reg,
        ))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("unused plugin(s)"),
        "expected unused plugin error:\n{err}"
    );
}

#[test]
fn testRunner_enforcesScreenshotBrowserPolicyAndBundlesWhiteBoxAssociate() {
    let dir = tempdir().unwrap();
    let spec = dir.path().join("button.test.ts");
    let shot = dir.path().join("button.screenshot.test.ts");
    let internal = dir.path().join("internal.ts");
    fs::write(&internal, "export const SECRET = 42;\n").unwrap();
    fs::write(
        &spec,
        "import { SECRET } from './internal';\nif (SECRET !== 42) throw new Error('bad');\n",
    )
    .unwrap();
    fs::write(&shot, "export const check = { screenshot: 'btn.png' };\n").unwrap();

    let rt = Builder::new_current_thread().enable_all().build().unwrap();
    let reg = PluginRegistry::new();

    // Browser mode without screenshot MUST fail.
    let err = rt
        .block_on(run_test(
            &TestArgs {
                target: "//ui:ui_test".into(),
                env: "browser".into(),
                screenshot: false,
                watch: false,
                manifest: None,
                artifact: None,
                test_files: vec![spec.clone()],
            },
            &reg,
        ))
        .unwrap_err()
        .to_string();
    assert!(err.contains("screenshot-based tests"), "{err}");

    // Screenshot test in browser mode passes.
    rt.block_on(run_test(
        &TestArgs {
            target: "//ui:ui_screenshot_test".into(),
            env: "browser".into(),
            screenshot: true,
            watch: false,
            manifest: None,
            artifact: None,
            test_files: vec![shot],
        },
        &reg,
    ))
    .unwrap();

    // White-box associate test with manifest bundles & passes cleanly.
    let mf = OxcManifest {
        label: "//ui:ui_test".into(),
        entry: "button.test.ts".into(),
        files: vec![
            FileEntry {
                short_path: "button.test.ts".into(),
                exec_path: spec.to_string_lossy().into_owned(),
                ..Default::default()
            },
            FileEntry {
                short_path: "internal.ts".into(),
                exec_path: internal.to_string_lossy().into_owned(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mf_path = dir.path().join("test_manifest.json");
    fs::write(&mf_path, serde_json::to_string(&mf).unwrap()).unwrap();
    rt.block_on(run_test(
        &TestArgs {
            target: "//ui:ui_test".into(),
            env: "happy-dom".into(),
            screenshot: false,
            watch: false,
            manifest: Some(mf_path),
            artifact: None,
            test_files: vec![spec],
        },
        &reg,
    ))
    .unwrap();
}

#[test]
fn devOnce_rawSourceManifest_buildsCleanly() {
    let dir = tempdir().unwrap();
    let entry = dir.path().join("main.ts");
    fs::write(
        &entry,
        "export const msg: string = 'DEV_OK'; console.log(msg);\n",
    )
    .unwrap();
    let mf = OxcManifest {
        label: "//app:app".into(),
        entry: "main.ts".into(),
        files: vec![FileEntry {
            short_path: "main.ts".into(),
            exec_path: entry.to_string_lossy().into_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mf_path = dir.path().join("dev_manifest.json");
    fs::write(&mf_path, serde_json::to_string(&mf).unwrap()).unwrap();
    let rt = Builder::new_current_thread().enable_all().build().unwrap();

    rt.block_on(run_dev(
        &DevArgs {
            manifest: mf_path,
            port: 0,
            watch: false,
            once: true,
        },
        &PluginRegistry::new(),
    ))
    .unwrap();
}

#[test]
fn synthesizeAndNpmFetchAndJsxPragma_workAsExpected() {
    let synth = render_synthesized_main(&[
        "oxc_banner_plugin::OxcBannerPlugin".into(),
        "oxc_define_plugin::OxcDefinePlugin".into(),
    ]);
    assert!(synth.contains("registry.register::<oxc_banner_plugin::OxcBannerPlugin>"));
    assert!(synth.contains("rolldown_runner::cli_main(registry)"));

    let pragma_out = prepend_inline_pragma(
        "#!/usr/bin/env node\nexport const X = () => <div/>;\n",
        "/* @jsxRuntime automatic @jsxImportSource react */ ",
    );
    assert_eq!(pragma_out.lines().count(), 2);

    let dir = tempdir().unwrap();
    let src = dir.path().join("react_src.js");
    fs::write(&src, "export const version = '19.0.0';\n").unwrap();
    let out_js = dir.path().join("out/react.js");
    let out_mf = dir.path().join("out/react.npm.json");
    run_npm_fetch(&NpmFetchArgs {
        package: "react".into(),
        version: "19.0.0".into(),
        registry: "https://registry.npmjs.org".into(),
        source_file: Some(src),
        out: out_js.clone(),
        manifest: out_mf.clone(),
    })
    .unwrap();
    assert!(fs::read_to_string(&out_js).unwrap().contains("19.0.0"));
    assert!(fs::read_to_string(&out_mf)
        .unwrap()
        .contains("react-19.0.0.tgz"));
}
