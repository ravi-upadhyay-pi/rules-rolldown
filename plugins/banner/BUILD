load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

rust.library(
    name: "banner",
    crate: "banner_plugin",
    root: "src/lib.rs",
    srcs: ["src/lib.rs"],
    edition: "2024",
    deps: ["//plugin_api:plugin_api"] + rust_deps.crates(["anyhow", "serde"]),
    visibility: ["PUBLIC"],
)
