load("@weld_rules//rules/rust:defs.weld", rust)

rust.test(
    name: "adapters_test",
    root: "adapters_test.rs",
    srcs: ["adapters_test.rs"],
    edition: "2024",
    data: ["//starlark:sources"],
    test_env: { STARLARK_SOURCES: "$(location //starlark:sources)" },
)

rust.test(
    name: "app_output_test",
    root: "app_output_test.rs",
    srcs: ["app_output_test.rs"],
    edition: "2024",
    data: ["//examples/basic_app:app"],
    test_env: { APP: "$(location //examples/basic_app:app)" },
)
