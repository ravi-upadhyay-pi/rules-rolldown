load("@third_party//rust_rules:defs.bzl", "rust_binary")

rust_binary(
    name = "rolldown-runner",
    srcs = ["src/main.rs"],
    crate_root = "src/main.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = [
        "//plugins/banner:banner",
        "//plugins/html:html",
        "//runner:runner",
    ],
)
