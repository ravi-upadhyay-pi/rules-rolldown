load("@third_party//rust_rules:defs.bzl", "rust_library", "rust_test")
load("//rules:rust_deps.bzl", "rust_deps")

rust_library(
    name = "graph",
    srcs = glob(["src/*.rs"]),
    crate = "library_graph",
    crate_root = "src/lib.rs",
    edition = "2024",
    visibility = [
        "//runner/...",
        "//typecheck/...",
    ],
    deps = rust_deps(
        "anyhow",
        "serde",
        "serde_json",
    ),
)

rust_test(
    name = "unit_test",
    srcs = glob(["src/*.rs"]),
    crate = "library_graph",
    crate_root = "src/lib.rs",
    edition = "2024",
    deps = rust_deps(
        "anyhow",
        "serde",
        "serde_json",
    ),
)
