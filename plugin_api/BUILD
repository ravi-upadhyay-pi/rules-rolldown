load("@third_party//rust_rules:defs.bzl", "rust_library")
load("//rules:rust_deps.bzl", "rust_deps")

rust_library(
    name = "plugin_api",
    srcs = glob(["src/*.rs"]),
    crate = "rolldown_plugin_api",
    crate_root = "src/lib.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = rust_deps(
        "anyhow",
        "rolldown_common",
        "rolldown_plugin",
        "serde",
        "serde_json",
    ),
)
