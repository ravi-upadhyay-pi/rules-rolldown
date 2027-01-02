load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

rust.library(
    name: "plugin_api",
    crate: "rolldown_plugin_api",
    root: "src/lib.rs",
    srcs: glob(["src/*.rs"]),
    edition: "2024",
    deps: rust_deps.crates(["anyhow", "rolldown_common", "rolldown_plugin", "serde", "serde_json"]),
    visibility: ["PUBLIC"],
)
