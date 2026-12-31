load("@third_party//rust_rules:defs.bzl", "rust_binary", "rust_library", "rust_test")
load("//rules:rust_deps.bzl", "rust_deps")

rust_binary(
    name = "rolldown-npm",
    srcs = ["src/main.rs"],
    crate_root = "src/main.rs",
    edition = "2024",
    visibility = ["PUBLIC"],
    deps = [":npm"] + rust_deps("anyhow", "clap"),
)

rust_library(
    name = "npm",
    srcs = glob(
        ["src/*.rs"],
        exclude = ["src/main.rs"],
    ),
    crate = "rolldown_npm",
    crate_root = "src/lib.rs",
    edition = "2024",
    deps = rust_deps(
        "anyhow",
        "base64",
        "flate2",
        "nodejs-semver",
        "serde",
        "serde_json",
        "serde_yaml_ng",
        "sha2",
        "tar",
    ),
)

rust_test(
    name = "add_test",
    srcs = [
        "tests/add.rs",
        "tests/archive.rs",
    ],
    crate_root = "tests/add.rs",
    edition = "2024",
    deps = [":npm"] + rust_deps("anyhow", "base64", "flate2", "serde_json", "sha2", "tar", "tempfile"),
)

rust_test(
    name = "lockfile_test",
    srcs = [
        "tests/archive.rs",
        "tests/lockfile.rs",
    ],
    crate_root = "tests/lockfile.rs",
    edition = "2024",
    deps = [
        ":npm",
        "//runner:runner",
        "//runner:test_support",
    ] + rust_deps("anyhow", "base64", "flate2", "serde_json", "sha2", "tar", "tempfile"),
)
