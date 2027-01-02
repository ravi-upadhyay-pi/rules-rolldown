load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:rust_deps.weld", rust_deps)

rust.binary(
    name: "rolldown-npm",
    crate: "rolldown_npm_bin",
    root: "src/main.rs",
    srcs: ["src/main.rs"],
    edition: "2024",
    deps: [":npm"] + rust_deps.crates(["anyhow", "clap"]),
    visibility: ["PUBLIC"],
)

rust.library(
    name: "npm",
    crate: "rolldown_npm",
    root: "src/lib.rs",
    srcs: glob(["src/*.rs"], exclude: ["src/main.rs"]),
    edition: "2024",
    deps: rust_deps.crates([
        "anyhow", "base64", "flate2", "nodejs-semver", "serde",
        "serde_json", "serde_yaml_ng", "sha2", "tar",
    ]),
)

rust.test(
    name: "add_test",
    root: "tests/add.rs",
    srcs: ["tests/add.rs", "tests/archive.rs"],
    edition: "2024",
    deps: [":npm"] + rust_deps.crates(["anyhow", "base64", "flate2", "serde_json", "sha2", "tar", "tempfile"]),
)

rust.test(
    name: "lockfile_test",
    root: "tests/lockfile.rs",
    srcs: ["tests/archive.rs", "tests/lockfile.rs"],
    edition: "2024",
    deps: [":npm", "//runner:runner", "//runner:test_support"] + rust_deps.crates([
        "anyhow", "base64", "flate2", "serde_json", "sha2", "tar", "tempfile",
    ]),
)
