load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:defs.weld", rolldown)
load("//rules:rust_deps.weld", rust_deps)
load("//tests:run_cmd.weld", run_cmd)
load("//tests:staged_dir.weld", staged)

const NODE_TYPES = ["//examples/basic_app:@types__node"]

rolldown.rolldown_test(
    name: "isolated_test",
    srcs: [
        "counter.ts",
        "isolated_first.test.ts",
        "isolated_second.test.ts",
        "styled.css",
    ],
    static_names: ["data"],
    static_files: [":data"],
    types: NODE_TYPES,
)

staged.staged_dir(
    name: "data",
    srcs: ["greeting.txt"],
)

rolldown.tsconfig(
    name: "dom",
    lib: ["esnext", "dom"],
)

// Tests that fail cannot be `rolldown_test` targets, so `runner_test` runs these.
rolldown.rolldown_lib(
    name: "failing_code",
    srcs: ["failing_code.ts"],
)

for name in ["rejects", "throws"] {
    rolldown.rolldown_lib(
        name: name,
        srcs: ["${name}.test.ts"],
        tsconfig: ":dom",
        deps: [":failing_code"],
    )
}

rolldown.rolldown_lib(
    name: "passes",
    srcs: ["passes.test.ts"],
)

for platform in ["browser", "node"] {
    rolldown.rolldown_bundle(
        name: "failing_${platform}",
        entry_names: ["passes.test", "rejects.test", "throws.test"],
        entries: [":passes", ":rejects", ":throws"],
        minify: false,
        platform: platform,
        sourcemap: true,
    )
}

rust.test(
    name: "runner_test",
    root: "runner_test.rs",
    srcs: ["runner_test.rs"],
    edition: "2024",
    runtime: ["shell", "chrome"],
    data: [
        ":failing_browser",
        "//happy_dom:happy_dom[happy_dom.mjs]",
        "@third_party//node:node",
        ":failing_node",
        "//cli:rolldown-runner",
    ],
    test_env: {
        PATH: "/usr/bin:/bin",
        ROLLDOWN_BROWSER: "/opt/google/chrome/chrome",
        BROWSER_BUNDLE: "$(location :failing_browser)",
        DOM: "$(location //happy_dom:happy_dom[happy_dom.mjs])",
        NODE: "$(location @third_party//node:node)",
        NODE_BUNDLE: "$(location :failing_node)",
        RUNNER: "$(location //cli:rolldown-runner)",
    },
)

run_cmd.run_cmd(name: "isolated_test_watch_cmd", target: ":isolated_test_watch")

rust.binary(
    name: "_watch_test",
    root: "watch_test.rs",
    srcs: ["watch_test.rs"],
    edition: "2024",
    flags: ["--test"],
    deps: rust_deps.crates(["tempfile"]),
    visibility: [],
)

run_cmd.run_cmd_test(
    name: "watch_test",
    bin: ":_watch_test",
    cmds: [":isolated_test_watch_cmd"],
    runtime: ["shell", "chrome"],
    data: [
        "//happy_dom:happy_dom[happy_dom.mjs]",
        "@third_party//node:node",
        "//cli:rolldown-runner",
        ":isolated_test_watch_cmd",
    ],
    test_env: {
        PATH: "/usr/bin:/bin",
        ROLLDOWN_BROWSER: "/opt/google/chrome/chrome",
        DOM: "$(location //happy_dom:happy_dom[happy_dom.mjs])",
        NODE: "$(location @third_party//node:node)",
        RUNNER: "$(location //cli:rolldown-runner)",
        WATCH: "$(location :isolated_test_watch_cmd)",
    },
)
