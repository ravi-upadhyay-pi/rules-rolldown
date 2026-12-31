load("@third_party//rust_rules:defs.bzl", "rust_test")
load(
    "//:defs.bzl",
    "banner_plugin",
    "html_plugin",
    "npm_lock_test",
    "npm_packages",
    "rolldown_bundle",
    "rolldown_lib",
    "rolldown_npm_lib",
    "rolldown_plugin",
    "rolldown_test",
    "rolldown_toolchain",
    "tsconfig",
)
load("//rules:rust_deps.bzl", "rust_deps")
load(":npm_lock.json", lock = "value")

npm_packages(lock)

npm_lock_test(
    name = "npm_lock_test",
    generated = "npm_lock.json",
    lockfile = "pnpm-lock.yaml",
)

# The entry library. A bundle has no sources of its own.
rolldown_lib(
    name = "main",
    srcs = ["app/main.tsx"],
    platforms = ["browser"],
    types = [":@types__react-dom"],
    deps = [
        ":ui",
        ":react",
        ":react-dom",
    ],
)

# Compiled and cached on its own; editing `:greeting` or React does not recompile it.
rolldown_lib(
    name = "ui",
    srcs = [
        "ui/button.css",
        "ui/button.tsx",
        "ui/counter.ts",
        "ui/icon.svg",
        "ui/translate.ts",
    ],
    bundle_imports = ["virtual:messages"],
    exports = {".": "ui/button.tsx"},
    module_name = "@app/ui",
    plugins = [":messages"],
    prebundle = True,
    types = [":@types__react"],
    deps = [
        ":greeting",
        ":react",
    ],
)

# A checked-out npm repository, used as is.
rolldown_npm_lib(
    name = "greeting",
    srcs = glob(["third_party/greeting/**"]),
    package_json = "third_party/greeting/package.json",
)

html_plugin(
    name = "html",
    title = "rules-rolldown example",
)

banner_plugin(
    name = "license",
    text = "/* rules-rolldown example, MIT license */",
)

# Also `weld run //examples/basic_app:app_dev_watch`.
rolldown_bundle(
    name = "app",
    entry = ":main",
    plugins = [
        ":html",
        ":license",
        ":messages",
    ],
    sourcemap = True,
    target = "es2020",
    visibility = ["//tests/..."],
)

_PLUGIN_DEPS = rust_deps(
    "oxc_allocator",
    "oxc_ast",
    "oxc_ast_visit",
    "oxc_parser",
    "oxc_span",
)

# This app's own plugin: collects messages from libraries and provides them to the bundle.
rolldown_plugin(
    name = "messages",
    srcs = ["messages_plugin/lib.rs"],
    scope = "both",
    typings = ["messages_plugin/messages.d.ts"],
    virtual_modules = ["virtual:messages"],
    deps = _PLUGIN_DEPS,
)

# A second plugin from the same crate, with a file as its option.
rolldown_plugin(
    name = "spanish",
    default_inputs = {"translations": "ui/spanish.json"},
    impl = ":messages_lib",
    plugin_name = "translate",
)

# Options of every target that does not set its own.
tsconfig(
    name = "tsconfig",
    no_unchecked_indexed_access = True,
)

# Set as `config = {"rolldown": {"toolchain": ...}}` in `WELD`, so every target can attach these plugins.
rolldown_toolchain(
    name = "toolchain",
    default_tsconfig = ":tsconfig",
    plugins = [
        ":messages",
        ":spanish",
    ],
    visibility = ["PUBLIC"],
)

_TEST_TYPES = [
    ":@types__node",
    ":@types__react",
    ":@types__react-dom",
]

[
    rolldown_test(
        name = "ui_test" + suffix,
        srcs = ["ui/button.test.tsx"],
        associates = [":ui"],
        force_raw = force_raw,
        plugins = [":messages"],
        types = _TEST_TYPES,
        deps = [
            ":react",
            ":react-dom",
        ],
    )
    for suffix, force_raw in {
        "": False,
        "_raw": True,
    }.items()
]

rolldown_test(
    name = "server_test",
    srcs = ["app/server.test.tsx"],
    env = "node",
    mode = "production",
    plugins = [":messages"],
    types = _TEST_TYPES,
    deps = [
        ":ui",
        ":react",
        ":react-dom",
    ],
)

# Needs an installed browser: `weld run //examples/basic_app:browser_test`.
rolldown_test(
    name = "browser_test",
    srcs = ["ui/button.browser.test.tsx"],
    env = "browser",
    plugins = [":messages"],
    screenshot = True,
    types = _TEST_TYPES,
    deps = [
        ":ui",
        ":react",
        ":react-dom",
    ],
)

# The plugin changes the test's own source, writing translations over its `t("…")` calls.
[
    rolldown_test(
        name = "translated_%s_test" % env.replace("-", "_"),
        srcs = ["ui/translated.test.tsx"],
        env = env,
        plugins = [":spanish"],
    )
    for env in [
        "node",
        "happy-dom",
        "browser",
    ]
]

# `:spanish` changes the test's own source, and `:messages` provides a module that `:ui` imports.
rolldown_test(
    name = "combined_plugins_test",
    srcs = ["ui/combined.test.tsx"],
    env = "node",
    plugins = [
        ":messages",
        ":spanish",
    ],
    types = _TEST_TYPES,
    deps = [
        ":ui",
        ":react",
        ":react-dom",
    ],
)

rust_test(
    name = "messages_plugin_test",
    srcs = ["messages_plugin/lib.rs"],
    crate_root = "messages_plugin/lib.rs",
    edition = "2024",
    deps = ["//:plugin_sdk"] + rust_deps("anyhow", "serde", "serde_json") + _PLUGIN_DEPS,
)
