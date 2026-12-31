load("@third_party//rust_rules:defs.bzl", "rust_library", "rust_test")
load("//rules:rust_deps.bzl", "rust_deps")

rust_library(
    name = "html",
    srcs = ["src/lib.rs"],
    crate = "html_plugin",
    crate_root = "src/lib.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = ["//plugin_api:plugin_api"] + rust_deps("anyhow", "serde"),
)

rust_test(
    name = "unit_test",
    srcs = ["src/lib.rs"],
    crate = "html_plugin",
    crate_root = "src/lib.rs",
    edition = "2024",
    deps = ["//plugin_api:plugin_api"] + rust_deps("anyhow", "serde"),
)
