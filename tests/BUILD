load("@third_party//rust_rules:defs.bzl", "rust_test")
load(":core_test.bzl", "check_core_helpers")
load(":npm_test.bzl", "check_npm_helpers")
load(":output_test.bzl", "check_output_helpers")
load(":plugin_test.bzl", "check_plugin_helpers")
load(":providers_test.bzl", "check_provider_helpers")
load(":runner_test.bzl", "check_runner_helpers")
load(":toolchain_test.bzl", "check_toolchain_helpers")
load(":tsconfig_test.bzl", "check_tsconfig_helpers")

check_core_helpers()
check_npm_helpers()
check_output_helpers()
check_plugin_helpers()
check_provider_helpers()
check_runner_helpers()
check_toolchain_helpers()
check_tsconfig_helpers()

rust_test(
    name = "adapters_test",
    srcs = ["adapters_test.rs"],
    crate_root = "adapters_test.rs",
    edition = "2024",
    env = {"STARLARK_SOURCES": "$(location //starlark:sources)"},
)

rust_test(
    name = "app_output_test",
    srcs = ["app_output_test.rs"],
    crate_root = "app_output_test.rs",
    edition = "2024",
    env = {"APP": "$(location //examples/basic_app:app)"},
)
