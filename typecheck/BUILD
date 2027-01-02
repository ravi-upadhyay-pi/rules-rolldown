load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

const SRCS = glob(["src/*.rs"], exclude: ["src/main.rs"])
const DEPS = ["//graph:graph"] + rust_deps.crates([
    "anyhow", "clap", "serde_json", "tsrs_compiler", "tsrs_core", "tsrs_module", "tsrs_tsoptions", "tsrs_vfs",
])

// Built separately from the runner so type checking does not wait on bundling crates.
rust.binary(
    name: "rolldown-typecheck",
    crate: "rolldown_typecheck_bin",
    root: "src/main.rs",
    srcs: ["src/main.rs"],
    edition: "2024",
    flags: ["-C", "strip=symbols"],
    deps: [":typecheck"],
    visibility: ["PUBLIC"],
)

rust.library(
    name: "typecheck",
    crate: "rolldown_typecheck",
    root: "src/lib.rs",
    srcs: SRCS,
    edition: "2024",
    deps: DEPS,
)

rust.test(
    name: "unit_test",
    crate: "rolldown_typecheck",
    root: "src/lib.rs",
    srcs: SRCS,
    edition: "2024",
    deps: DEPS + rust_deps.crates(["tempfile"]),
)

rust.test(
    name: "typecheck_test",
    root: "tests/typecheck.rs",
    srcs: ["tests/typecheck.rs"],
    edition: "2024",
    deps: [":typecheck", "//graph:graph"] + rust_deps.crates(["anyhow", "tempfile"]),
)
