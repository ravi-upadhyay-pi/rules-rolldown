load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

const SRCS = glob(["src/*.rs"]) + ["src/dev.html", "src/hmr.js"]
const DEPS = ["//graph:graph", "//plugin_api:plugin_api"] + rust_deps.crates([
    "anyhow", "arcstr", "base64", "clap", "fast-glob", "lightningcss",
    "nodejs-built-in-modules", "oxc_allocator", "oxc_ast", "oxc_ast_visit",
    "oxc_codegen", "oxc_diagnostics", "oxc_parser", "oxc_resolver",
    "oxc_semantic", "oxc_span", "oxc_transformer", "oxc_transformer_plugins",
    "rayon", "rolldown", "rolldown_common", "rolldown_dev", "rolldown_error",
    "rolldown_plugin", "rolldown_sourcemap", "serde", "serde_json", "sha2",
    "string_wizard", "tempfile", "tokio",
])

rust.library(
    name: "runner",
    crate: "rules_rolldown",
    root: "src/lib.rs",
    srcs: SRCS,
    edition: "2024",
    deps: DEPS,
    visibility: ["PUBLIC"],
)

rust.test(
    name: "unit_test",
    crate: "rules_rolldown",
    root: "src/lib.rs",
    srcs: SRCS,
    edition: "2024",
    runtime: ["shell"],
    test_env: { PATH: "/usr/bin:/bin" },
    deps: DEPS,
)

// Builds small projects on disk, for the tests of this package and `//npm`.
rust.library(
    name: "test_support",
    root: "tests/test_support.rs",
    srcs: ["tests/test_support.rs"],
    edition: "2024",
    deps: [":runner"] + rust_deps.crates(["anyhow", "rolldown_common", "rquickjs", "serde_json", "tempfile"]),
    visibility: ["//npm/..."],
)

for name in ["check", "compile", "dev", "npm", "output", "parity", "plugins", "static_files", "styles"] {
    let extra = if name == "dev" { ["src/hmr.js"] } else { [] }
    let rt = if name == "dev" { ["shell", "chrome"] } else { [] }
    let tenv = if name == "dev" { { PATH: "/usr/bin:/bin", ROLLDOWN_BROWSER: "/opt/google/chrome/chrome" } } else { {} }
    rust.test(
        name: "${name}_test",
        root: "tests/${name}.rs",
        srcs: ["tests/${name}.rs"] + extra,
        edition: "2024",
        runtime: rt,
        test_env: tenv,
        deps: [":runner", ":test_support"] + rust_deps.crates(["anyhow", "rolldown_common", "serde", "serde_json"]),
    )
}
