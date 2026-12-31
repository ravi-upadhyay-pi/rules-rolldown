load("@third_party//rust_rules:defs.bzl", "rust_library")
load("//rules:rust_deps.bzl", "rust_deps")

rust_library(
    name = "banner",
    srcs = ["src/lib.rs"],
    crate = "banner_plugin",
    crate_root = "src/lib.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = ["//plugin_api:plugin_api"] + rust_deps("anyhow", "serde"),
)
