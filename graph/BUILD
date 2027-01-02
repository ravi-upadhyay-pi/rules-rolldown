load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

const DEPS = rust_deps.crates(["anyhow", "serde", "serde_json"])

rust.library(
    name: "graph",
    crate: "library_graph",
    root: "src/lib.rs",
    srcs: glob(["src/*.rs"]),
    edition: "2024",
    deps: DEPS,
    visibility: ["//runner/...", "//typecheck/..."],
)

rust.test(
    name: "unit_test",
    crate: "library_graph",
    root: "src/lib.rs",
    srcs: glob(["src/*.rs"]),
    edition: "2024",
    deps: DEPS + rust_deps.crates(["tempfile"]),
)
