load("@third_party//rust_rules:defs.bzl", "rust_binary", "rust_library", "rust_test")
load("//rules:rust_deps.bzl", "rust_deps")

_SRCS = glob(
    ["src/*.rs"],
    exclude = ["src/main.rs"],
)

_DEPS = ["//graph:graph"] + rust_deps(
    "anyhow",
    "clap",
    "serde_json",
    "tsrs_compiler",
    "tsrs_core",
    "tsrs_module",
    "tsrs_tsoptions",
    "tsrs_vfs",
)

# Built separately from the runner so type checking does not wait on bundling crates.
rust_binary(
    name = "rolldown-typecheck",
    srcs = ["src/main.rs"],
    crate_root = "src/main.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = [":typecheck"],
)

rust_library(
    name = "typecheck",
    srcs = _SRCS,
    crate = "rolldown_typecheck",
    crate_root = "src/lib.rs",
    edition = "2024",
    deps = _DEPS,
)

rust_test(
    name = "unit_test",
    srcs = _SRCS,
    crate = "rolldown_typecheck",
    crate_root = "src/lib.rs",
    edition = "2024",
    deps = _DEPS + rust_deps("tempfile"),
)

rust_test(
    name = "typecheck_test",
    srcs = ["tests/typecheck.rs"],
    crate_root = "tests/typecheck.rs",
    edition = "2024",
    deps = [
        ":typecheck",
        "//graph:graph",
    ] + rust_deps("anyhow", "tempfile"),
)
