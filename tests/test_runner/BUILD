load("@third_party//rust_rules:defs.bzl", "rust_test")
load("//:defs.bzl", "rolldown_bundle", "rolldown_lib", "rolldown_test", "tsconfig")
load("//tests:staged_dir.bzl", "staged_dir")
load("//rules:rust_deps.bzl", "rust_deps")

_NODE_TYPES = ["//examples/basic_app:@types__node"]

rolldown_test(
    name = "isolated_test",
    srcs = [
        "counter.ts",
        "isolated_first.test.ts",
        "isolated_second.test.ts",
        "styled.css",
    ],
    static_files = {"data": ":data"},
    types = _NODE_TYPES,
)

staged_dir(
    name = "data",
    srcs = ["greeting.txt"],
)

tsconfig(
    name = "dom",
    lib = [
        "esnext",
        "dom",
    ],
)

# Tests that fail cannot be `rolldown_test` targets, so `runner_test` runs these.
rolldown_lib(
    name = "failing_code",
    srcs = ["failing_code.ts"],
)

[
    rolldown_lib(
        name = name,
        srcs = [name + ".test.ts"],
        tsconfig = ":dom",
        deps = [":failing_code"],
    )
    for name in [
        "rejects",
        "throws",
    ]
]

rolldown_lib(
    name = "passes",
    srcs = ["passes.test.ts"],
)

[
    rolldown_bundle(
        name = "failing_" + platform,
        entries = {
            "passes.test": ":passes",
            "rejects.test": ":rejects",
            "throws.test": ":throws",
        },
        minify = False,
        platform = platform,
        sourcemap = True,
    )
    for platform in [
        "browser",
        "node",
    ]
]

rust_test(
    name = "runner_test",
    srcs = ["runner_test.rs"],
    crate_root = "runner_test.rs",
    edition = "2024",
    env = {
        "BROWSER_BUNDLE": "$(location :failing_browser)",
        "DOM": "$(location //happy_dom:happy_dom[happy_dom.mjs])",
        "NODE": "$(location @third_party//node:node)",
        "NODE_BUNDLE": "$(location :failing_node)",
        "RUNNER": "$(location //cli:rolldown-runner)",
    },
)

rust_test(
    name = "watch_test",
    srcs = ["watch_test.rs"],
    crate_root = "watch_test.rs",
    edition = "2024",
    env = {
        "DOM": "$(location //happy_dom:happy_dom[happy_dom.mjs])",
        "NODE": "$(location @third_party//node:node)",
        "RUNNER": "$(location //cli:rolldown-runner)",
        "WATCH": "$(exe :isolated_test_watch)",
    },
    deps = rust_deps("tempfile"),
)
