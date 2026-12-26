// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

#![allow(non_snake_case)]

use crate::{check_manifest, DepCheckManifest, DirectDepSpec, SourceFileEntry};
use std::collections::BTreeMap;
use std::fs;
use tempfile::tempdir;

#[test]
fn check_manifest_validStrictDepsAndExports_succeeds() {
    let dir = tempdir().unwrap();
    let app_dir = dir.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(
        app_dir.join("main.ts"),
        "import { createElement } from 'react';\nimport { GreetingButton } from '@app/ui';\nexport const out = createElement('div', null, GreetingButton('ok'));\n",
    )
    .unwrap();

    let manifest = DepCheckManifest {
        label: "//app:entry".into(),
        platform: "browser".into(),
        srcs: vec![SourceFileEntry {
            short_path: "app/main.ts".into(),
            exec_path: "app/main.ts".into(),
        }],
        deps: vec![
            DirectDepSpec {
                label: "//app:react".into(),
                owned_files: vec!["app/react.js".into()],
                module_name: Some("react".into()),
                exports: BTreeMap::from([(".".into(), "app/react.js".into())]),
                ..Default::default()
            },
            DirectDepSpec {
                label: "//app:ui".into(),
                owned_files: vec!["app/ui/button.ts".into(), "app/ui/internal.ts".into()],
                module_name: Some("@app/ui".into()),
                exports: BTreeMap::from([(".".into(), "app/ui/button.ts".into())]),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let summary = check_manifest(&manifest, dir.path()).unwrap();

    assert_eq!(summary.checked_js_files, 1);
    assert_eq!(summary.credited_deps, vec!["//app:react", "//app:ui"]);
}

#[test]
fn check_manifest_undeclaredImport_failsStrictDeps() {
    let dir = tempdir().unwrap();
    let app_dir = dir.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(
        app_dir.join("main.ts"),
        "import { secret } from '../other/secret';\nexport const x = secret;\n",
    )
    .unwrap();
    let manifest = DepCheckManifest {
        label: "//app:entry".into(),
        platform: "browser".into(),
        srcs: vec![SourceFileEntry {
            short_path: "app/main.ts".into(),
            exec_path: "app/main.ts".into(),
        }],
        ..Default::default()
    };

    let err = check_manifest(&manifest, dir.path())
        .unwrap_err()
        .to_string();

    assert!(
        err.contains("cannot resolve import '../other/secret'"),
        "{err}"
    );
}

#[test]
fn check_manifest_unusedDepAndKeepDeps_enforcesBothRules() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("main.ts"), "export const x = 1;\n").unwrap();
    let unused_manifest = DepCheckManifest {
        label: "//app:entry".into(),
        platform: "browser".into(),
        srcs: vec![SourceFileEntry {
            short_path: "main.ts".into(),
            exec_path: "main.ts".into(),
        }],
        deps: vec![DirectDepSpec {
            label: "//app:unused".into(),
            owned_files: vec!["unused.ts".into()],
            ..Default::default()
        }],
        ..Default::default()
    };

    let err = check_manifest(&unused_manifest, dir.path())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("unused direct dependency '//app:unused'"),
        "{err}"
    );

    let kept_manifest = DepCheckManifest {
        keep_deps: vec!["//app:unused".into()],
        ..unused_manifest
    };
    assert!(check_manifest(&kept_manifest, dir.path()).is_ok());
}

#[test]
fn check_manifest_exportsBoundaryViolation_failsFast() {
    let dir = tempdir().unwrap();
    let app_dir = dir.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(
        app_dir.join("main.ts"),
        "import { hidden } from '../ui/internal';\nexport const x = hidden;\n",
    )
    .unwrap();
    let manifest = DepCheckManifest {
        label: "//app:entry".into(),
        platform: "browser".into(),
        srcs: vec![SourceFileEntry {
            short_path: "app/main.ts".into(),
            exec_path: "app/main.ts".into(),
        }],
        deps: vec![DirectDepSpec {
            label: "//ui:ui".into(),
            owned_files: vec!["ui/button.ts".into(), "ui/internal.ts".into()],
            module_name: Some("@app/ui".into()),
            exports: BTreeMap::from([(".".into(), "ui/button.ts".into())]),
            ..Default::default()
        }],
        ..Default::default()
    };

    let err = check_manifest(&manifest, dir.path())
        .unwrap_err()
        .to_string();

    assert!(err.contains("blocked by `exports` boundary"), "{err}");
}

#[test]
fn check_manifest_nodeBuiltins_allowedOnlyOnNodePlatform() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("cli.ts"),
        "import path from 'node:path';\nexport const sep = path.sep;\n",
    )
    .unwrap();
    let browser_manifest = DepCheckManifest {
        label: "//app:web".into(),
        platform: "browser".into(),
        srcs: vec![SourceFileEntry {
            short_path: "cli.ts".into(),
            exec_path: "cli.ts".into(),
        }],
        ..Default::default()
    };
    let node_manifest = DepCheckManifest {
        label: "//app:cli".into(),
        platform: "node".into(),
        ..browser_manifest.clone()
    };

    let err = check_manifest(&browser_manifest, dir.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("Node.js built-in 'node:path'"), "{err}");
    assert!(check_manifest(&node_manifest, dir.path()).is_ok());
}
