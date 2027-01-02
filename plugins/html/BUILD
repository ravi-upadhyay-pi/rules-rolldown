load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

const DEPS = ["//plugin_api:plugin_api"] + rust_deps.crates(["anyhow", "serde"])

rust.library(
    name: "html",
    crate: "html_plugin",
    root: "src/lib.rs",
    srcs: ["src/lib.rs"],
    edition: "2024",
    deps: DEPS,
    visibility: ["PUBLIC"],
)

rust.test(
    name: "unit_test",
    crate: "html_plugin",
    root: "src/lib.rs",
    srcs: ["src/lib.rs"],
    edition: "2024",
    deps: DEPS,
)
