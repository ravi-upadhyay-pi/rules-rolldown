load("@third_party//rust_rules:defs.bzl", "rust_binary", "rust_test")
load(
    "//:defs.bzl",
    "banner_plugin",
    "html_plugin",
    "rolldown_bundle",
    "rolldown_lib",
    "rolldown_npm_lib",
    "rolldown_plugin",
    "rolldown_runner",
    "rolldown_test",
    "rolldown_toolchain",
    "tsconfig",
)
load(":stock_only_toolchain.bzl", "stock_only_toolchain")

rolldown_plugin(
    name = "evaluate",
    srcs = ["plugin.rs"],
    runtime_deps = [":evaluate-runtime"],
    tools = {"upper": ":upper"},
    tsconfig = ":jsx",
    typings = ["evaluate.d.ts"],
)

rust_binary(
    name = "upper",
    srcs = ["upper.rs"],
    crate_root = "upper.rs",
    edition = "2024",
)

tsconfig(
    name = "jsx",
    jsx = "react",
    jsx_factory = "h",
)

rolldown_npm_lib(
    name = "evaluate-runtime",
    srcs = glob(["runtime/*"]),
    package_json = "runtime/package.json",
)

# Links a plugin of this package and one of another.
rolldown_runner(
    name = "runner",
    plugins = [
        ":evaluate",
        "//examples/basic_app:messages",
    ],
)

# The import check reads what the plugin produces, although TypeScript cannot parse this file.
rolldown_lib(
    name = "evaluated",
    srcs = ["evaluated.tsx"],
    plugins = [":evaluate"],
    runner = ":runner",
    typecheck = False,
)

rolldown_lib(
    name = "typed",
    srcs = ["typed.tsx"],
    plugins = [":evaluate"],
    prebundle = True,
    runner = ":runner",
)

rolldown_lib(
    name = "untyped",
    srcs = ["untyped.ts"],
    deps = [":typed"],
)

rolldown_test(
    name = "evaluate_test",
    srcs = ["evaluate.test.tsx"],
    env = "node",
    plugins = [":evaluate"],
    runner = ":runner",
    deps = [
        ":evaluated",
        ":typed",
        ":untyped",
    ],
)

stock_only_toolchain(
    name = "stock_only",
    base = "//examples/basic_app:toolchain",
)

html_plugin(
    name = "html",
    entries = ["stock"],
    public_path = "./",
)

banner_plugin(
    name = "banner",
    text = "// stock",
)

# These build only because they use the stock runner, as does `:stock_bundle_dev`.
rolldown_lib(
    name = "stock",
    srcs = ["stock.ts"],
    _toolchain = ":stock_only",
)

rolldown_bundle(
    name = "stock_bundle",
    _toolchain = ":stock_only",
    entries = {
        "stock": ":stock",
        # The link has no use for the plugin of a library that is already compiled.
        "typed": ":typed",
    },
    plugins = [
        ":banner",
        ":html",
    ],
)

rust_test(
    name = "stock_bundle_test",
    srcs = ["stock_bundle_test.rs"],
    crate_root = "stock_bundle_test.rs",
    edition = "2024",
    env = {"BUNDLE": "$(location :stock_bundle)"},
)

rolldown_toolchain(
    name = "evaluating",
    runner = ":runner",
    visibility = ["PUBLIC"],
)

rolldown_bundle(
    name = "browser_bundle",
    _toolchain = ":evaluating",
    entry = ":typed",
    # Otherwise unused code is left out, which is all of it.
    entry_exports = True,
)

rust_test(
    name = "browser_bundle_test",
    srcs = ["browser_bundle_test.rs"],
    crate_root = "browser_bundle_test.rs",
    edition = "2024",
    env = {
        "BUNDLE": "$(location :browser_bundle)",
        "CUSTOM_RUNNER": "$(exe :runner)",
        "DEV": "$(exe :browser_bundle_dev)",
        "DEV_WATCH": "$(exe :browser_bundle_dev_watch)",
        "STOCK_DEV": "$(exe :stock_bundle_dev)",
        "STOCK_RUNNER": "$(exe //cli:rolldown-runner)",
    },
)
