# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Unit tests for the build-system-agnostic pure-Starlark core (`//starlark`)."""

load(
    "//starlark:exports.bzl",
    "build_export_entry_map",
    "dedupe_ts_over_js_records",
    "file_rel_path",
    "is_code_export_path",
    "is_dts_path",
    "lower_exports_dict",
    "normalize_path",
    "prebundle_entry_stem",
    "resolve_entry_short_path",
    "strip_code_ext",
)
load(
    "//starlark:graph.bzl",
    "build_direct_prebundled_deps",
    "check_scope_ownership",
    "collect_mode_scopes",
    "decode_kv_entries",
    "dedupe_preserve_order",
    "encode_kv_entries",
    "validate_cli_registry_specs",
)
load(
    "//starlark:manifest.bzl",
    "build_bundle_manifest",
    "build_depcheck_manifest",
    "build_prebundle_manifest",
    "bundle_cli_args",
    "plugin_registration_spec",
    "prebundle_cli_args",
    "render_cli_main_rs",
    "render_cli_registry_rs",
    "sanitize_rust_ident",
)
load(
    "//starlark:test_policy.bzl",
    "BROWSER_TEST_ENV",
    "DEFAULT_TEST_ENV",
    "generated_test_target_names",
    "resolve_test_env",
    "test_cli_args",
)
load(
    "//starlark:validation.bzl",
    "check_virtual_module_contracts",
    "lower_bundle_entries",
    "merge_tsconfigs",
    "resolve_bundle_format",
    "resolve_module_name",
    "validate_attached_plugins",
    "validate_cli_plugins",
    "validate_module_types",
    "validate_plugin_definition",
    "validate_rolldown_bundle_args",
    "validate_rolldown_lib_args",
    "validate_tsconfig",
    "validate_virtual_specifiers",
)

def _assert_eq(actual, expected, label):
    if actual != expected:
        fail("%s: expected %r, got %r" % (label, expected, actual))

def _test_exports():
    _assert_eq(is_dts_path("types/foo.d.ts"), True, "is_dts_path_true")
    _assert_eq(is_dts_path("src/foo.ts"), False, "is_dts_path_false")
    _assert_eq(is_code_export_path("ui/button.ts"), True, "is_code_export_ts")
    _assert_eq(is_code_export_path("ui/button.d.ts"), False, "is_code_export_dts")
    _assert_eq(is_code_export_path("ui/styles.css"), False, "is_code_export_css")
    _assert_eq(strip_code_ext("ui/button.tsx"), "ui/button", "strip_code_ext")
    _assert_eq(normalize_path("a/b/../c/./d.ts"), "a/c/d.ts", "normalize_path")
    _assert_eq(
        prebundle_entry_stem("examples/basic_app/ui/button.ts", "examples/basic_app"),
        "ui/button",
        "prebundle_entry_stem",
    )
    inferred = lower_exports_dict("lib", None, srcs = ["index.ts"], prebundle = True)
    _assert_eq(inferred["keys"], ["."], "lower_exports_inferred_single_src")
    _assert_eq(inferred["targets"], ["index.ts"], "lower_exports_inferred_target")
    explicit = lower_exports_dict("lib", {".": "ui/button.ts", "./badge": "ui/badge.ts"}, prebundle = True)
    _assert_eq(explicit["keys"], [".", "./badge"], "lower_exports_explicit_sorted")
    entry_map = build_export_entry_map(
        "//examples/basic_app:ui",
        {".": "examples/basic_app/ui/button.ts", "./badge": "examples/basic_app/ui/badge.ts"},
        "examples/basic_app",
    )
    _assert_eq(
        entry_map,
        {
            "examples/basic_app/ui/button.ts": "ui/button.mjs",
            "examples/basic_app/ui/badge.ts": "ui/badge.mjs",
        },
        "build_export_entry_map",
    )
    _assert_eq(file_rel_path("pkg/sub/a.svg", "pkg/"), "sub/a.svg", "file_rel_path_pkg")
    _assert_eq(
        resolve_entry_short_path("examples/basic_app", "", "app/main.ts", ["examples/basic_app/app/main.ts"]),
        "examples/basic_app/app/main.ts",
        "resolve_entry_short_path",
    )
    deduped = dedupe_ts_over_js_records([
        {"short_path": "a/foo.ts", "extension": "ts"},
        {"short_path": "a/foo.js", "extension": "js"},
        {"short_path": "a/bar.js", "extension": "js"},
    ])
    _assert_eq([r["short_path"] for r in deduped], ["a/foo.ts", "a/bar.js"], "dedupe_ts_over_js")

def _test_validation():
    _assert_eq(resolve_module_name("lib", module_name = "@app/ui"), "@app/ui", "resolve_module_name")
    _assert_eq(resolve_module_name("lib", package_name = "@app/ui"), "@app/ui", "resolve_package_name_alias")
    ts = validate_tsconfig("lib", {"jsx": "react-jsx", "jsxImportSource": "preact"})
    _assert_eq(ts["jsxImportSource"], "preact", "validate_tsconfig")
    merged_ts = merge_tsconfigs(
        "lib",
        [{"label": "//p:react", "tsconfig": {"jsx": "react-jsx", "lib": ["esnext"]}}],
        {"jsxImportSource": "react"},
    )
    _assert_eq(merged_ts["jsx"], "react-jsx", "merge_tsconfigs_jsx")
    _assert_eq(validate_module_types("lib", {".svg": "dataurl"}), {".svg": "dataurl"}, "validate_module_types")
    _assert_eq(validate_virtual_specifiers("p", "virtual_modules", ["virtual:env"]), ("virtual:env",), "virtual_specs")
    validate_plugin_definition("p", scope = "bundle", modes = ["prod", "dev"], emits_entry = True)
    validate_rolldown_lib_args("ui", srcs = ["ui/button.ts"], prebundle = True)
    validate_rolldown_bundle_args("app", deps = [":app_entry"], entry = "app/main.ts")
    lowered_entries = lower_bundle_entries("app", {"main": ":app_entry", "worker": ":worker_lib"})
    _assert_eq(lowered_entries["entry_names"], ["main", "worker"], "lower_bundle_entries")
    _assert_eq(resolve_bundle_format("", is_dir = True, platform = "browser"), "esm", "resolve_bundle_format")
    validate_attached_plugins(
        "//app:bundle",
        [{"plugin": "oxc_banner_plugin::OxcBannerPlugin", "label": "//p:banner", "scope": "both"}],
        ("bundle", "both"),
    )
    validate_cli_plugins(
        "//app:bundle",
        "//app:cli",
        ["oxc_banner_plugin::OxcBannerPlugin"],
        [("oxc_banner_plugin::OxcBannerPlugin", "//app:bundle")],
    )
    check_virtual_module_contracts(
        "//app:bundle",
        [{"plugin": "p::Env", "label": "//p:env", "owner": "//lib:a"}],
        ["p::Env"],
    )

def _test_graph_and_manifest():
    _assert_eq(dedupe_preserve_order(["b", "a", "b"]), ["b", "a"], "dedupe_preserve_order")
    _assert_eq(decode_kv_entries(encode_kv_entries({"k": "v", "a": "1"})), {"a": "1", "k": "v"}, "kv_roundtrip")
    check_scope_ownership("//app:app", [
        {"label": "//a:a", "srcs": ["a/x.ts"]},
        {"label": "//b:b", "srcs": ["b/y.ts"]},
    ])
    scope_res = collect_mode_scopes(
        [{
            "scope": {
                "label": "//ui:ui",
                "module_name": "@app/ui",
                "exports": {".": "ui/button.ts"},
                "srcs": ["ui/button.ts"],
                "plugins": [{"plugin": "p::Def", "options": {}, "modes": ["prod"], "track_usage": True}],
            },
            "is_prod_prebundled": False,
        }],
        "prod",
        associate_labels = ["//ui:ui"],
    )
    _assert_eq(scope_res["scopes"][0]["exports"], {}, "associate_relaxes_exports")
    _assert_eq(scope_res["required_plugins"], [("p::Def", "//ui:ui")], "collect_mode_scopes_plugins")
    direct_pb = build_direct_prebundled_deps(
        [{"label": "//ui:ui", "exports": {".": "ui/button.ts"}, "prebundle_dir_short_path": "ui_prebundle"}],
        associate_labels = [],
    )
    _assert_eq(direct_pb[0]["prebundle_dir"], "ui_prebundle", "build_direct_prebundled_deps")
    specs = validate_cli_registry_specs(
        "//app:cli",
        [{"plugin": "p::A", "label": "//p:a"}],
        [{"plugin": "p::B", "label": "//p:b"}],
    )
    _assert_eq([s["plugin"] for s in specs], ["p::A", "p::B"], "validate_cli_registry_specs")

    dc = build_depcheck_manifest("//a:lib", "", "browser", False, {}, [], [], [], [], [], [])
    _assert_eq(dc["platform"], "browser", "build_depcheck_manifest")
    pb = build_prebundle_manifest("//a:lib", "", "a", {".": "a/index.ts"}, [], {}, {"label": "//a:lib"})
    _assert_eq(pb["target"], "esnext", "build_prebundle_manifest")
    bm = build_bundle_manifest("//a:app", "", "a", "a/main.ts", {}, "browser", "esnext", {}, [], [], {}, [], [], [], [], {}, {}, [], {}, [], [], [])
    _assert_eq(bm["entry"], "a/main.ts", "build_bundle_manifest")
    _assert_eq("--external-deps" in prebundle_cli_args("m.json", "out", sourcemap = True), True, "prebundle_cli_args")
    _assert_eq("--dir-output" in bundle_cli_args("m.json", "out", dir_output = True), True, "bundle_cli_args")
    _assert_eq(plugin_registration_spec("oxc_banner_plugin", "OxcBannerPlugin"), "oxc_banner_plugin::OxcBannerPlugin", "plugin_spec")
    reg_rs = render_cli_registry_rs(["dep_cli"], ["oxc_banner_plugin::OxcBannerPlugin"])
    _assert_eq("dep_cli::register(registry)?;" in reg_rs, True, "render_cli_registry_rs_dep")
    _assert_eq("registry.register::<oxc_banner_plugin::OxcBannerPlugin>" in reg_rs, True, "render_cli_registry_rs_plugin")
    main_rs = render_cli_main_rs("rdcli_app")
    _assert_eq("rdcli_app::register(&mut registry)?;" in main_rs, True, "render_cli_main_rs")
    ident = sanitize_rust_ident("examples/basic_app", "app-cli")
    _assert_eq(ident.startswith("rdcli_app_cli_"), True, "sanitize_rust_ident")

def _test_policy():
    _assert_eq(resolve_test_env(False), DEFAULT_TEST_ENV, "default_happy_dom")
    _assert_eq(resolve_test_env(True, "browser"), BROWSER_TEST_ENV, "screenshot_browser")
    _assert_eq(generated_test_target_names("ui", True), ["ui_test", "ui_test_watch", "ui_screenshot_test", "ui_screenshot_test_watch"], "generated_names")
    args = test_cli_args("//ui:ui_test", "happy-dom", screenshot = False, test_file_paths = ["ui/button.test.ts"])
    _assert_eq(args, ["test", "--target", "//ui:ui_test", "--env", "happy-dom", "--test-file", "ui/button.test.ts"], "test_cli_args")

def _starlark_core_test_impl(ctx):
    _test_exports()
    _test_validation()
    _test_graph_and_manifest()
    _test_policy()

    out = ctx.actions.declare_file(ctx.label.name + ".sh")
    ctx.actions.write(
        output = out,
        is_executable = True,
        content = "#!/bin/sh\necho 'All pure-Starlark core assertions passed.'\n",
    )
    return [DefaultInfo(executable = out)]

starlark_core_test = rule(
    implementation = _starlark_core_test_impl,
    test = True,
)
