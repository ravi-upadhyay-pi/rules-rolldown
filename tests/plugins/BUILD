load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:defs.weld", rolldown)
load("//tests:run_cmd.weld", run_cmd)
load(":stock_only_toolchain.weld", sot)

rolldown.rolldown_plugin(
    name: "evaluate",
    srcs: ["plugin.rs"],
    runtime_deps: [":evaluate-runtime"],
    tool_names: ["upper"],
    tools: [":upper"],
    tsconfig: ":jsx",
    typings: ["evaluate.d.ts"],
)

rust.binary(
    name: "upper",
    root: "upper.rs",
    srcs: ["upper.rs"],
    edition: "2024",
)

rolldown.tsconfig(
    name: "jsx",
    jsx: "react",
    jsx_factory: "h",
)

rolldown.rolldown_npm_lib(
    name: "evaluate-runtime",
    srcs: glob(["runtime/*"]),
    package_json: "runtime/package.json",
)

// Links a plugin of this package and one of another.
rolldown.rolldown_runner(
    name: "runner",
    plugins: [":evaluate", "//examples/basic_app:messages"],
)

// The import check reads what the plugin produces, although TypeScript cannot parse this file.
rolldown.rolldown_lib(
    name: "evaluated",
    srcs: ["evaluated.tsx"],
    plugins: [":evaluate"],
    runner: ":runner",
    typecheck: false,
)

rolldown.rolldown_lib(
    name: "typed",
    srcs: ["typed.tsx"],
    plugins: [":evaluate"],
    prebundle: true,
    runner: ":runner",
)

rolldown.rolldown_lib(
    name: "untyped",
    srcs: ["untyped.ts"],
    deps: [":typed"],
)

rolldown.rolldown_test(
    name: "evaluate_test",
    srcs: ["evaluate.test.tsx"],
    env: "node",
    plugins: [":evaluate"],
    runner: ":runner",
    deps: [":evaluated", ":typed", ":untyped"],
)

sot.stock_only_toolchain(
    name: "stock_only",
    base: "//examples/basic_app:toolchain",
)

rolldown.html_plugin(
    name: "html",
    entries: ["stock"],
    public_path: "./",
)

rolldown.banner_plugin(
    name: "banner",
    text: "// stock",
)

// These build only because they use the stock runner, as does `:stock_bundle_dev`.
rolldown.rolldown_lib(
    name: "stock",
    srcs: ["stock.ts"],
    tc: ":stock_only",
)

rolldown.rolldown_bundle(
    name: "stock_bundle",
    entry_names: ["stock", "typed"],
    entries: [":stock", ":typed"],
    plugins: [":banner", ":html"],
    tc: ":stock_only",
)

rust.test(
    name: "stock_bundle_test",
    root: "stock_bundle_test.rs",
    srcs: ["stock_bundle_test.rs"],
    edition: "2024",
    data: [":stock_bundle"],
    test_env: { BUNDLE: "$(location :stock_bundle)" },
)

rolldown.rolldown_toolchain(
    name: "evaluating",
    node: "@third_party//node:node",
    runner: ":runner",
    visibility: ["PUBLIC"],
)

rolldown.rolldown_bundle(
    name: "browser_bundle",
    entry: ":typed",
    // Otherwise unused code is left out, which is all of it.
    entry_exports: true,
    tc: ":evaluating",
)

run_cmd.run_cmd(name: "browser_bundle_dev_cmd", target: ":browser_bundle_dev")
run_cmd.run_cmd(name: "browser_bundle_dev_watch_cmd", target: ":browser_bundle_dev_watch")
run_cmd.run_cmd(name: "stock_bundle_dev_cmd", target: ":stock_bundle_dev")

rust.binary(
    name: "_browser_bundle_test",
    root: "browser_bundle_test.rs",
    srcs: ["browser_bundle_test.rs"],
    edition: "2024",
    flags: ["--test"],
    visibility: [],
)

run_cmd.run_cmd_test(
    name: "browser_bundle_test",
    bin: ":_browser_bundle_test",
    cmds: [":browser_bundle_dev_cmd", ":browser_bundle_dev_watch_cmd", ":stock_bundle_dev_cmd"],
    data: [
        ":browser_bundle",
        ":runner",
        ":browser_bundle_dev_cmd",
        ":browser_bundle_dev_watch_cmd",
        ":stock_bundle_dev_cmd",
        "@rules_rolldown//cli:rolldown-runner",
    ],
    test_env: {
        BUNDLE: "$(location :browser_bundle)",
        CUSTOM_RUNNER: "$(location :runner)",
        DEV: "$(location :browser_bundle_dev_cmd)",
        DEV_WATCH: "$(location :browser_bundle_dev_watch_cmd)",
        STOCK_DEV: "$(location :stock_bundle_dev_cmd)",
        STOCK_RUNNER: "$(location @rules_rolldown//cli:rolldown-runner)",
    },
)
