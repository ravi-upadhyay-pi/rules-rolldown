// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

#![allow(non_snake_case)]

use crate::{
    split_specifier, ModuleMappings, PackageExports, ResolveError, ResolveMode, ResolveOptions,
    ResolvedTarget, TargetScope,
};
use std::collections::BTreeMap;

#[test]
fn resolve_specifier_relativeTsAndRemappedJs_resolvesToTs() {
    let scope = TargetScope::new(
        "//pkg:lib",
        vec!["pkg/index.ts".into(), "pkg/util.ts".into()],
        vec![],
        ModuleMappings::default(),
        vec![],
        None,
    );
    let opts = ResolveOptions::default();

    let extless = scope
        .resolve_specifier(
            &split_specifier("./util"),
            Some("pkg/index.ts"),
            ResolveMode::JsTs,
            &opts,
            false,
        )
        .unwrap();
    let remapped = scope
        .resolve_specifier(
            &split_specifier("./util.js"),
            Some("pkg/index.ts"),
            ResolveMode::JsTs,
            &opts,
            false,
        )
        .unwrap();

    assert_eq!(extless, Some(ResolvedTarget::File("pkg/util.ts".into())));
    assert_eq!(remapped, Some(ResolvedTarget::File("pkg/util.ts".into())));
}

#[test]
fn resolve_specifier_ambiguousSiblingExtensions_returnsError() {
    let scope = TargetScope::new(
        "//pkg:lib",
        vec!["pkg/foo.ts".into(), "pkg/foo.tsx".into()],
        vec![],
        ModuleMappings::default(),
        vec![],
        None,
    );

    let err = scope
        .resolve_specifier(
            &split_specifier("./foo"),
            Some("pkg/main.ts"),
            ResolveMode::JsTs,
            &ResolveOptions::default(),
            false,
        )
        .unwrap_err();

    assert!(matches!(err, ResolveError::AmbiguousSibling { .. }));
}

#[test]
fn resolve_specifier_exportsBoundary_allowsExportedAndBlocksPrivate() {
    let exports = PackageExports::new(
        "//ui:ui",
        Some("@app/ui".into()),
        BTreeMap::from([
            (".".into(), "ui/button.ts".into()),
            ("./badge".into(), "ui/badge.ts".into()),
        ]),
    )
    .unwrap();
    let scope = TargetScope::new(
        "//ui:ui",
        vec![
            "ui/button.ts".into(),
            "ui/badge.ts".into(),
            "ui/internal.ts".into(),
        ],
        vec![],
        ModuleMappings::default(),
        vec![],
        Some(exports),
    );
    let opts = ResolveOptions::default();

    let root = scope
        .resolve_specifier(
            &split_specifier("@app/ui"),
            Some("app/main.ts"),
            ResolveMode::JsTs,
            &opts,
            true,
        )
        .unwrap();
    let sub = scope
        .resolve_specifier(
            &split_specifier("@app/ui/badge"),
            Some("app/main.ts"),
            ResolveMode::JsTs,
            &opts,
            true,
        )
        .unwrap();
    let blocked_subpath = scope
        .resolve_specifier(
            &split_specifier("@app/ui/internal"),
            Some("app/main.ts"),
            ResolveMode::JsTs,
            &opts,
            true,
        )
        .unwrap_err();
    let blocked_relative = scope
        .resolve_specifier(
            &split_specifier("../ui/internal"),
            Some("app/main.ts"),
            ResolveMode::JsTs,
            &opts,
            true,
        )
        .unwrap_err();

    assert_eq!(root, Some(ResolvedTarget::File("ui/button.ts".into())));
    assert_eq!(sub, Some(ResolvedTarget::File("ui/badge.ts".into())));
    assert!(matches!(
        blocked_subpath,
        ResolveError::ExportsBoundaryViolation { .. }
    ));
    assert!(matches!(
        blocked_relative,
        ResolveError::ExportsBoundaryViolation { .. }
    ));
}

#[test]
fn packageExports_wildcardKey_failsFast() {
    let err = PackageExports::new(
        "//ui:ui",
        Some("@app/ui".into()),
        BTreeMap::from([("./*".into(), "ui/index.ts".into())]),
    )
    .unwrap_err();

    assert!(matches!(err, ResolveError::WildcardExportNotAllowed { .. }));
}

#[test]
fn resolve_specifier_workspacePrefix_resolvesCleanly() {
    let scope = TargetScope::new(
        "//shared:shared",
        vec!["shared/format.ts".into()],
        vec![],
        ModuleMappings::default(),
        vec![],
        None,
    );
    let opts = ResolveOptions {
        reject_sibling_ambiguity: true,
        workspace_prefix: "my_workspace".into(),
    };

    let resolved = scope
        .resolve_specifier(
            &split_specifier("my_workspace/shared/format"),
            Some("app/main.ts"),
            ResolveMode::JsTs,
            &opts,
            true,
        )
        .unwrap();

    assert_eq!(
        resolved,
        Some(ResolvedTarget::File("shared/format.ts".into()))
    );
}
