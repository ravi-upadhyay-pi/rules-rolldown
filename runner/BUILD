load("@third_party//rust_rules:defs.bzl", "rust_library", "rust_test")
load("//rules:rust_deps.bzl", "rust_deps")

_SRCS = glob(["src/*.rs"]) + ["src/dev.html", "src/hmr.js"]

_DEPS = [
    "//graph:graph",
    "//plugin_api:plugin_api",
] + rust_deps(
    "anyhow",
    "arcstr",
    "base64",
    "clap",
    "fast-glob",
    "lightningcss",
    "nodejs-built-in-modules",
    "oxc_allocator",
    "oxc_ast",
    "oxc_ast_visit",
    "oxc_codegen",
    "oxc_diagnostics",
    "oxc_parser",
    "oxc_resolver",
    "oxc_semantic",
    "oxc_span",
    "oxc_transformer",
    "oxc_transformer_plugins",
    "rayon",
    "rolldown",
    "rolldown_common",
    "rolldown_dev",
    "rolldown_error",
    "rolldown_plugin",
    "rolldown_sourcemap",
    "serde",
    "serde_json",
    "sha2",
    "string_wizard",
    "tempfile",
    "tokio",
)

rust_library(
    name = "runner",
    srcs = _SRCS,
    crate = "rules_rolldown",
    crate_root = "src/lib.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = _DEPS,
)

rust_test(
    name = "unit_test",
    srcs = _SRCS,
    crate = "rules_rolldown",
    crate_root = "src/lib.rs",
    edition = "2024",
    deps = _DEPS,
)

# Builds small projects on disk, for the tests of this package and `//npm`.
rust_library(
    name = "test_support",
    srcs = ["tests/test_support.rs"],
    crate_root = "tests/test_support.rs",
    edition = "2024",
    visibility = ["//npm/..."],
    deps = [":runner"] + rust_deps(
        "anyhow",
        "rolldown_common",
        "rquickjs",
        "serde_json",
        "tempfile",
    ),
)

[
    rust_test(
        name = name + "_test",
        srcs = ["tests/%s.rs" % name] + (["src/hmr.js"] if name == "dev" else []),
        crate_root = "tests/%s.rs" % name,
        edition = "2024",
        deps = [
            ":runner",
            ":test_support",
        ] + rust_deps("anyhow", "rolldown_common", "serde", "serde_json"),
    )
    for name in [
        "check",
        "compile",
        "dev",
        "npm",
        "output",
        "parity",
        "plugins",
        "static_files",
        "styles",
    ]
]
