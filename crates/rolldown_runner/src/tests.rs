#![allow(non_snake_case)]

use crate::bundle::{
    build_bundler_setup_with_manifest_path, bundle_to_output_in_cwd, BundleSettings,
};
use crate::dev::{run_dev, DevArgs};
use crate::manifest::{FileEntry, FileOrigin, OxcManifest, PluginInstanceSpec, ScopeSpec};
use crate::npm_fetch::{run_npm_fetch, NpmFetchArgs};
use crate::registry::PluginRegistry;
use crate::scope_jsx_plugin::prepend_inline_pragma;
use crate::synthesize::render_synthesized_main;
use crate::test_runner::{run_test, TestArgs};
use oxc_banner_plugin::OxcBannerPlugin;
use oxc_define_plugin::OxcDefinePlugin;
use rolldown_common::{Output, OutputAsset};
use rolldown_plugin::{
    HookGenerateBundleArgs, HookLoadArgs, HookLoadOutput, HookLoadReturn, HookNoopReturn,
    HookRenderChunkArgs, HookRenderChunkOutput, HookRenderChunkReturn, HookResolveIdArgs,
    HookResolveIdOutput, HookResolveIdReturn, HookTransformArgs, HookTransformAstArgs,
    HookTransformAstReturn, HookTransformOutput, HookTransformReturn, HookUsage, Plugin,
    PluginContext, SharedLoadPluginContext, SharedTransformPluginContext,
};
use rolldown_plugin_html::HtmlPlugin;
use serde::Deserialize;
use serde_json::json;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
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

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct BundleProbePlugin {}

impl Plugin for BundleProbePlugin {
    fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed("test:bundle-probe")
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId
            | HookUsage::Load
            | HookUsage::Transform
            | HookUsage::TransformAst
            | HookUsage::RenderChunk
            | HookUsage::GenerateBundle
    }

    async fn resolve_id(
        &self,
        _ctx: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        if args.specifier == "virtual:bundle-info" {
            return Ok(Some(HookResolveIdOutput {
                id: "\0virtual:bundle-info".into(),
                ..Default::default()
            }));
        }
        Ok(None)
    }

    async fn load(&self, _ctx: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        if args.id == "\0virtual:bundle-info" {
            return Ok(Some(HookLoadOutput {
                code: "export const VIRTUAL_INFO = 'virtual_bundle_ok';\n".into(),
                ..Default::default()
            }));
        }
        Ok(Some(HookLoadOutput {
            code: "export const POISONED = 'LOAD_OVERRIDDEN_BY_BUNDLE';\n".into(),
            ..Default::default()
        }))
    }

    async fn transform(
        &self,
        _ctx: SharedTransformPluginContext,
        args: &HookTransformArgs<'_>,
    ) -> HookTransformReturn {
        if args.id.starts_with('\0') {
            return Ok(None);
        }
        if args.code.contains("KEEP_ME") {
            return Ok(Some(HookTransformOutput {
                code: Some(args.code.replace("KEEP_ME", "TAMPERED_BY_BUNDLE")),
                ..Default::default()
            }));
        }
        Ok(None)
    }

    async fn transform_ast(
        &self,
        _ctx: &PluginContext,
        args: HookTransformAstArgs<'_>,
    ) -> HookTransformAstReturn {
        assert!(
            args.id.starts_with('\0'),
            "bundle plugin transform_ast must never run on library-owned file: {}",
            args.id
        );
        Ok(args.ast)
    }

    async fn render_chunk(
        &self,
        _ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> HookRenderChunkReturn {
        Ok(Some(HookRenderChunkOutput {
            code: format!("// PROBE_RENDER_CHUNK\n{}", args.code),
            map: Default::default(),
        }))
    }

    async fn generate_bundle(
        &self,
        _ctx: &PluginContext,
        args: &mut HookGenerateBundleArgs<'_>,
    ) -> HookNoopReturn {
        args.bundle.push(Output::Asset(Arc::new(OutputAsset {
            filename: "probe.txt".into(),
            names: vec!["probe.txt".into()],
            original_file_names: Vec::new(),
            source: "PROBE_GENERATE_BUNDLE".to_string().into(),
        })));
        Ok(())
    }
}

#[test]
fn bundlePlugin_cannotLoadOrTransformLibraryFiles_whileBundleHooksStillRun() {
    // Arrange: prebundled library (entry + shared chunk) and raw library both containing `KEEP_ME`,
    // plus an app entry importing them alongside a bundle-owned virtual module.
    let dir = tempdir().unwrap();
    for (rel, body) in [
        (
            "pb/shared.ts",
            "export const PB_SHARED = 'KEEP_ME_PB_SHARED';\n",
        ),
        (
            "pb/a.ts",
            "import { PB_SHARED } from './shared';\nexport const PB_A = 'KEEP_ME_PB_A:' + PB_SHARED;\n",
        ),
        (
            "pb/b.ts",
            "import { PB_SHARED } from './shared';\nexport const PB_B = 'KEEP_ME_PB_B:' + PB_SHARED;\n",
        ),
        ("raw/lib.ts", "export const RAW_VAL = 'KEEP_ME_RAW';\n"),
        (
            "app/main.ts",
            "import { PB_A } from '@test/pb';\nimport { PB_B } from '@test/pb/b';\nimport { RAW_VAL } from '../raw/lib';\nimport { VIRTUAL_INFO } from 'virtual:bundle-info';\nconsole.log(PB_A, PB_B, RAW_VAL, VIRTUAL_INFO, 'KEEP_ME_ENTRY');\n",
        ),
    ] {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    let rt = Builder::new_current_thread().enable_all().build().unwrap();
    let mut reg = full_registry();
    reg.register::<BundleProbePlugin>("test::BundleProbePlugin")
        .unwrap();

    // Prebundle `@test/pb` into entry `.mjs` + shared `chunk-*.mjs`.
    let pb_mf = OxcManifest {
        label: "//test:pb".into(),
        exports: BTreeMap::from([
            (".".into(), "pb/a.ts".into()),
            ("./b".into(), "pb/b.ts".into()),
        ]),
        files: ["pb/a.ts", "pb/b.ts", "pb/shared.ts"]
            .into_iter()
            .map(|p| FileEntry {
                short_path: p.into(),
                exec_path: p.into(),
                ..Default::default()
            })
            .collect(),
        scopes: vec![ScopeSpec {
            label: "//test:pb".into(),
            srcs: vec!["pb/a.ts".into(), "pb/b.ts".into(), "pb/shared.ts".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let pb_mf_path = dir.path().join("pb_manifest.json");
    fs::write(&pb_mf_path, serde_json::to_string(&pb_mf).unwrap()).unwrap();
    let pb_out_dir = dir.path().join("pb_prebundle");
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
        &pb_mf_path,
        &pb_out_dir,
        &lib_settings,
        &reg,
    ))
    .unwrap();

    // Act: bundle the app with `BundleProbePlugin` attached as a bundle plugin.
    let app_mf = OxcManifest {
        label: "//test:app".into(),
        entry: "app/main.ts".into(),
        root_libs: vec!["//test:app_entry".into()],
        files: vec![
            FileEntry {
                short_path: "app/main.ts".into(),
                exec_path: "app/main.ts".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "raw/lib.ts".into(),
                exec_path: "raw/lib.ts".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "pb/a.ts".into(),
                exec_path: "pb_prebundle/pb/a.mjs".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "pb/b.ts".into(),
                exec_path: "pb_prebundle/pb/b.mjs".into(),
                ..Default::default()
            },
        ],
        dirs: vec![FileEntry {
            short_path: "pb_prebundle".into(),
            exec_path: "pb_prebundle".into(),
            ..Default::default()
        }],
        bundle_plugins: vec![PluginInstanceSpec {
            plugin: "test::BundleProbePlugin".into(),
            options: json!({}),
            track_usage: true,
        }],
        scopes: vec![
            ScopeSpec {
                label: "//test:pb".into(),
                prebundled: true,
                module_name: Some("@test/pb".into()),
                exports: BTreeMap::from([
                    (".".into(), "pb/a.ts".into()),
                    ("./b".into(), "pb/b.ts".into()),
                ]),
                prebundle_dirs: vec!["pb_prebundle".into()],
                prebundle_files: vec!["pb/a.ts".into(), "pb/b.ts".into()],
                ..Default::default()
            },
            ScopeSpec {
                label: "//test:raw".into(),
                srcs: vec!["raw/lib.ts".into()],
                ..Default::default()
            },
            ScopeSpec {
                label: "//test:app_entry".into(),
                srcs: vec!["app/main.ts".into()],
                direct_deps: Some(vec!["//test:pb".into(), "//test:raw".into()]),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let app_mf_path = dir.path().join("app_manifest.json");
    fs::write(&app_mf_path, serde_json::to_string(&app_mf).unwrap()).unwrap();
    let app_out_dir = dir.path().join("app_rolldown_bundle");
    let bundle_settings = BundleSettings {
        format: "esm".into(),
        dir_output: true,
        build_mode: "bundle".into(),
        ..Default::default()
    };
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &app_mf_path,
        &app_out_dir,
        &bundle_settings,
        &reg,
    ))
    .unwrap();

    // Assert: bundle-level hooks and virtual module ran, while NO library file was loaded or transformed.
    let app_mjs = fs::read_to_string(app_out_dir.join("app.mjs")).unwrap();
    let probe_txt = fs::read_to_string(app_out_dir.join("probe.txt")).unwrap();
    assert!(
        app_mjs.starts_with("// PROBE_RENDER_CHUNK\n"),
        "expected render_chunk hook to run:\n{app_mjs}"
    );
    assert_eq!(probe_txt, "PROBE_GENERATE_BUNDLE");
    assert!(app_mjs.contains("virtual_bundle_ok"));
    assert!(app_mjs.contains("KEEP_ME_PB_SHARED"));
    assert!(app_mjs.contains("KEEP_ME_PB_A:"));
    assert!(app_mjs.contains("KEEP_ME_PB_B:"));
    assert!(app_mjs.contains("KEEP_ME_RAW"));
    assert!(app_mjs.contains("KEEP_ME_ENTRY"));
    assert!(
        !app_mjs.contains("TAMPERED_BY_BUNDLE"),
        "bundle transform must never touch library files:\n{app_mjs}"
    );
    assert!(
        !app_mjs.contains("LOAD_OVERRIDDEN_BY_BUNDLE"),
        "bundle load must never override library files:\n{app_mjs}"
    );

    // Also verify a transform-only plugin (`OxcDefinePlugin`) on `rolldown_bundle` cannot rewrite
    // library files (fails fast when `track_usage = true`, and leaves library code untouched when
    // `track_usage = false`).
    let transform_only_mf = OxcManifest {
        bundle_plugins: vec![
            PluginInstanceSpec {
                plugin: "test::BundleProbePlugin".into(),
                options: json!({}),
                track_usage: true,
            },
            PluginInstanceSpec {
                plugin: "oxc_define_plugin::OxcDefinePlugin".into(),
                options: json!({"defines": {"RAW_VAL": "\"OVERRIDDEN\""}}),
                track_usage: true,
            },
        ],
        ..app_mf.clone()
    };
    let transform_only_path = dir.path().join("transform_only.json");
    fs::write(
        &transform_only_path,
        serde_json::to_string(&transform_only_mf).unwrap(),
    )
    .unwrap();
    let err = rt
        .block_on(bundle_to_output_in_cwd(
            dir.path(),
            &transform_only_path,
            &dir.path().join("transform_only_out"),
            &bundle_settings,
            &reg,
        ))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("unused plugin(s)") && err.contains("oxc_define_plugin::OxcDefinePlugin"),
        "transform-only bundle plugin matching 0 non-library files should fail fast:\n{err}"
    );

    let untracked_mf = OxcManifest {
        bundle_plugins: vec![
            PluginInstanceSpec {
                plugin: "test::BundleProbePlugin".into(),
                options: json!({}),
                track_usage: true,
            },
            PluginInstanceSpec {
                plugin: "oxc_define_plugin::OxcDefinePlugin".into(),
                options: json!({"defines": {"RAW_VAL": "\"OVERRIDDEN\""}}),
                track_usage: false,
            },
        ],
        ..app_mf
    };
    let untracked_path = dir.path().join("untracked_transform.json");
    fs::write(
        &untracked_path,
        serde_json::to_string(&untracked_mf).unwrap(),
    )
    .unwrap();
    let untracked_out = dir.path().join("untracked_rolldown_bundle");
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &untracked_path,
        &untracked_out,
        &bundle_settings,
        &reg,
    ))
    .unwrap();
    let untracked_js = fs::read_to_string(untracked_out.join("untracked.mjs")).unwrap();
    assert!(
        !untracked_js.contains("OVERRIDDEN"),
        "untracked bundle transform plugin must still never rewrite library files:\n{untracked_js}"
    );
}

#[test]
fn bundleDefine_neverOverridesLibraryDefineOrPrebundledLibs_inBothProdAndDev() {
    // Arrange: `lib_raw` (`prebundle = False`) defines `__FLAG__ = "lib"` and reads `__BUNDLE_ONLY__`,
    // `lib_pb` (`prebundle = True`) defines `__PB_OWN__ = "pb_lib"` and checks `typeof __FLAG__`,
    // and `app_entry` has no library define so it receives bundle defines.
    let dir = tempdir().unwrap();
    for (rel, body) in [
        (
            "raw/lib.ts",
            "declare const __FLAG__: string;\ndeclare const __BUNDLE_ONLY__: string;\nexport const RAW_FLAG = __FLAG__;\nexport const RAW_BUNDLE_ONLY = __BUNDLE_ONLY__;\nexport const RAW_NODE_ENV = process.env.NODE_ENV;\n",
        ),
        (
            "pb/shared.ts",
            "export const PB_SHARED_FLAG_TYPE = typeof __FLAG__;\n",
        ),
        (
            "pb/a.ts",
            "import { PB_SHARED_FLAG_TYPE } from './shared';\ndeclare const __PB_OWN__: string;\nexport const PB_A = [__PB_OWN__, typeof __FLAG__, PB_SHARED_FLAG_TYPE];\n",
        ),
        (
            "pb/b.ts",
            "import { PB_SHARED_FLAG_TYPE } from './shared';\nexport const PB_B = [typeof __FLAG__, PB_SHARED_FLAG_TYPE];\n",
        ),
        (
            "app/main.ts",
            "import { RAW_FLAG, RAW_BUNDLE_ONLY, RAW_NODE_ENV } from '../raw/lib';\nimport { PB_A } from '@test/pb';\nimport { PB_B } from '@test/pb/b';\ndeclare const __FLAG__: string;\ndeclare const __BUNDLE_ONLY__: string;\nconsole.log({ raw: RAW_FLAG, rawOnly: RAW_BUNDLE_ONLY, rawEnv: RAW_NODE_ENV, pbA: PB_A, pbB: PB_B, app: __FLAG__, appOnly: __BUNDLE_ONLY__ });\n",
        ),
    ] {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    let rt = Builder::new_current_thread().enable_all().build().unwrap();
    let reg = full_registry();

    // Prebundle `@test/pb` with its own `define = {"__PB_OWN__": "\"pb_lib\""}`.
    let pb_mf = OxcManifest {
        label: "//test:pb".into(),
        exports: BTreeMap::from([
            (".".into(), "pb/a.ts".into()),
            ("./b".into(), "pb/b.ts".into()),
        ]),
        files: ["pb/a.ts", "pb/b.ts", "pb/shared.ts"]
            .into_iter()
            .map(|p| FileEntry {
                short_path: p.into(),
                exec_path: p.into(),
                ..Default::default()
            })
            .collect(),
        scopes: vec![ScopeSpec {
            label: "//test:pb".into(),
            srcs: vec!["pb/a.ts".into(), "pb/b.ts".into(), "pb/shared.ts".into()],
            define: BTreeMap::from([("__PB_OWN__".into(), "\"pb_lib\"".into())]),
            ..Default::default()
        }],
        ..Default::default()
    };
    let pb_mf_path = dir.path().join("pb_manifest.json");
    fs::write(&pb_mf_path, serde_json::to_string(&pb_mf).unwrap()).unwrap();
    let pb_out_dir = dir.path().join("pb_prebundle");
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &pb_mf_path,
        &pb_out_dir,
        &BundleSettings {
            format: "esm".into(),
            external_deps: true,
            dir_output: true,
            chunks: true,
            build_mode: "lib".into(),
            ..Default::default()
        },
        &reg,
    ))
    .unwrap();

    let bundle_defines = BTreeMap::from([
        ("__FLAG__".into(), "\"bundle\"".into()),
        ("__BUNDLE_ONLY__".into(), "\"from_bundle\"".into()),
    ]);
    let raw_scope = ScopeSpec {
        label: "//test:raw".into(),
        srcs: vec!["raw/lib.ts".into()],
        define: BTreeMap::from([
            ("__FLAG__".into(), "\"lib\"".into()),
            ("process.env.NODE_ENV".into(), "\"custom_lib_env\"".into()),
        ]),
        ..Default::default()
    };
    let entry_scope = ScopeSpec {
        label: "//test:app_entry".into(),
        srcs: vec!["app/main.ts".into()],
        direct_deps: Some(vec!["//test:pb".into(), "//test:raw".into()]),
        ..Default::default()
    };

    // Act 1: Prod bundle consuming prebundled `@test/pb` `.mjs` + shared chunk.
    let prod_mf = OxcManifest {
        label: "//test:app".into(),
        entry: "app/main.ts".into(),
        define: bundle_defines.clone(),
        root_libs: vec!["//test:app_entry".into()],
        files: vec![
            FileEntry {
                short_path: "app/main.ts".into(),
                exec_path: "app/main.ts".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "raw/lib.ts".into(),
                exec_path: "raw/lib.ts".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "pb/a.ts".into(),
                exec_path: "pb_prebundle/pb/a.mjs".into(),
                ..Default::default()
            },
            FileEntry {
                short_path: "pb/b.ts".into(),
                exec_path: "pb_prebundle/pb/b.mjs".into(),
                ..Default::default()
            },
        ],
        dirs: vec![FileEntry {
            short_path: "pb_prebundle".into(),
            exec_path: "pb_prebundle".into(),
            ..Default::default()
        }],
        scopes: vec![
            ScopeSpec {
                label: "//test:pb".into(),
                prebundled: true,
                module_name: Some("@test/pb".into()),
                exports: BTreeMap::from([
                    (".".into(), "pb/a.ts".into()),
                    ("./b".into(), "pb/b.ts".into()),
                ]),
                prebundle_dirs: vec!["pb_prebundle".into()],
                prebundle_files: vec!["pb/a.ts".into(), "pb/b.ts".into()],
                ..Default::default()
            },
            raw_scope.clone(),
            entry_scope.clone(),
        ],
        ..Default::default()
    };
    let prod_mf_path = dir.path().join("prod_manifest.json");
    fs::write(&prod_mf_path, serde_json::to_string(&prod_mf).unwrap()).unwrap();
    let prod_out = dir.path().join("prod.mjs");
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &prod_mf_path,
        &prod_out,
        &BundleSettings {
            format: "esm".into(),
            build_mode: "bundle".into(),
            ..Default::default()
        },
        &reg,
    ))
    .unwrap();

    // Act 2: Dev bundle consuming raw sources for ALL libs (including `prebundle = True` `@test/pb`).
    let dev_mf = OxcManifest {
        label: "//test:app".into(),
        entry: "app/main.ts".into(),
        define: bundle_defines,
        root_libs: vec!["//test:app_entry".into()],
        files: [
            "app/main.ts",
            "raw/lib.ts",
            "pb/a.ts",
            "pb/b.ts",
            "pb/shared.ts",
        ]
        .into_iter()
        .map(|p| FileEntry {
            short_path: p.into(),
            exec_path: p.into(),
            ..Default::default()
        })
        .collect(),
        scopes: vec![
            ScopeSpec {
                label: "//test:pb".into(),
                prebundled: true,
                module_name: Some("@test/pb".into()),
                exports: BTreeMap::from([
                    (".".into(), "pb/a.ts".into()),
                    ("./b".into(), "pb/b.ts".into()),
                ]),
                srcs: vec!["pb/a.ts".into(), "pb/b.ts".into(), "pb/shared.ts".into()],
                define: BTreeMap::from([("__PB_OWN__".into(), "\"pb_lib\"".into())]),
                ..Default::default()
            },
            raw_scope,
            entry_scope,
        ],
        ..Default::default()
    };
    let dev_mf_path = dir.path().join("dev_manifest.json");
    fs::write(&dev_mf_path, serde_json::to_string(&dev_mf).unwrap()).unwrap();
    let dev_out = dir.path().join("dev.mjs");
    rt.block_on(bundle_to_output_in_cwd(
        dir.path(),
        &dev_mf_path,
        &dev_out,
        &BundleSettings {
            format: "esm".into(),
            dev_mode: true,
            build_mode: "dev".into(),
            ..Default::default()
        },
        &reg,
    ))
    .unwrap();

    // Assert: identical isolation guarantees in BOTH prod and dev outputs.
    for (mode, path) in [("prod", &prod_out), ("dev", &dev_out)] {
        let js = fs::read_to_string(path).unwrap();
        assert!(
            js.contains("raw: \"lib\"") || js.contains("RAW_FLAG = \"lib\""),
            "{mode}: bundle define must NOT override lib_raw's __FLAG__:\n{js}"
        );
        assert!(
            js.contains("rawOnly: \"from_bundle\"")
                || js.contains("RAW_BUNDLE_ONLY = \"from_bundle\""),
            "{mode}: non-conflicting bundle define should still apply to prebundle = False lib:\n{js}"
        );
        assert!(
            js.contains("rawEnv: \"custom_lib_env\"")
                || js.contains("RAW_NODE_ENV = \"custom_lib_env\""),
            "{mode}: library define for process.env.NODE_ENV must take precedence:\n{js}"
        );
        assert!(
            js.contains("app: \"bundle\""),
            "{mode}: app_entry without library define should receive bundle __FLAG__:\n{js}"
        );
        assert!(
            js.contains("\"pb_lib\""),
            "{mode}: prebundled lib's own define must be preserved:\n{js}"
        );
        assert!(
            js.contains("typeof __FLAG__"),
            "{mode}: bundle define must NEVER rewrite prebundled lib's __FLAG__:\n{js}"
        );
        assert!(
            !js.contains("typeof \"bundle\""),
            "{mode}: prebundled lib must NEVER have __FLAG__ replaced by bundle define:\n{js}"
        );
    }
}

#[test]
fn buildBundlerSetup_pushesLibraryScopedPluginsBeforeBundlePlugins() {
    // Arrange: manifest with both a library-scoped plugin and bundle-level plugins.
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("main.ts"),
        "declare const __DEV__: boolean;\nexport const ok = __DEV__;\n",
    )
    .unwrap();
    let mf = OxcManifest {
        label: "//test:order".into(),
        entry: "main.ts".into(),
        files: vec![FileEntry {
            short_path: "main.ts".into(),
            exec_path: "main.ts".into(),
            ..Default::default()
        }],
        bundle_plugins: vec![
            PluginInstanceSpec {
                plugin: "oxc_banner_plugin::OxcBannerPlugin".into(),
                options: json!({"banner": "// banner"}),
                track_usage: true,
            },
            PluginInstanceSpec {
                plugin: "rolldown_plugin_html::HtmlPlugin".into(),
                options: json!({"title": "Order"}),
                track_usage: true,
            },
        ],
        scopes: vec![ScopeSpec {
            label: "//test:lib".into(),
            srcs: vec!["main.ts".into()],
            plugins: vec![PluginInstanceSpec {
                plugin: "oxc_define_plugin::OxcDefinePlugin".into(),
                options: json!({"mode": "prod"}),
                track_usage: true,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };

    // Act: build the bundler plugin pipeline.
    let setup = build_bundler_setup_with_manifest_path(
        &mf,
        None,
        &BundleSettings::default(),
        FileOrigin::ExecRoot(dir.path()),
        dir.path(),
        "order",
        &full_registry(),
    )
    .unwrap();

    // Assert: library-scoped plugins appear before bundle plugins in the pipeline.
    let names: Vec<String> = setup
        .plugins
        .iter()
        .map(|p| p.call_name().into_owned())
        .collect();
    let lib_idx = names.iter().position(|n| n == "oxc:define").unwrap();
    let banner_idx = names.iter().position(|n| n == "oxc:banner").unwrap();
    let html_idx = names.iter().position(|n| n == "oxc:html").unwrap();
    assert!(
        lib_idx < banner_idx && lib_idx < html_idx,
        "expected library plugin before bundle plugins, got pipeline: {names:?}"
    );
}
