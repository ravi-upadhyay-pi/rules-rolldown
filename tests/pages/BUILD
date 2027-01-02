load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:defs.weld", rolldown)
load("//tests:run_cmd.weld", run_cmd)

for name in ["admin", "lazy"] {
    rolldown.rolldown_lib(
        name: name,
        srcs: ["${name}.css", "${name}.ts"],
        exports: { ".": "${name}.ts" },
        platforms: ["browser"],
        deps: [":shared"],
    )
}

rolldown.rolldown_lib(
    name: "app",
    srcs: ["app.css", "app.ts"],
    exports: { ".": "app.ts" },
    platforms: ["browser"],
    prebundle: true,
    deps: [":lazy", ":shared"],
)

rolldown.rolldown_lib(
    name: "shared",
    srcs: ["dot.svg", "shared.css", "shared.ts"],
    exports: { ".": "shared.ts" },
    platforms: ["browser"],
)

const ENTRY_NAMES = ["app", "pages/admin"]
const ENTRIES = [":app", ":admin"]
const PAGES = [
    rolldown.html_page(path: "admin/index.html", entries: ["pages/admin"], template: "admin.html"),
    rolldown.html_page(path: "index.html", title: "Shop", entries: ["app"]),
]

rolldown.html_plugin(
    name: "absolute_html",
    pages: PAGES,
    public_path: "/absolute",
)

rolldown.html_plugin(
    name: "relative_html",
    pages: PAGES,
    public_path: "./",
)

rolldown.html_plugin(
    name: "script_html",
    public_path: "./",
)

// Everything is in a directory of its own, so wrong URLs lead nowhere.
rolldown.rolldown_bundle(
    name: "absolute",
    entry_names: ENTRY_NAMES,
    entries: ENTRIES,
    filenames: rolldown.filenames(
        asset: "media/[name]-[hash][extname]",
        chunk: "js/parts/[hash].js",
        entry: "js/[name].js",
        stylesheet: "css/[name]-[hash].css",
        stylesheet_chunk: "css/parts/[name]-[hash:6].css",
    ),
    plugins: [":absolute_html"],
    sourcemap: true,
    target: "es2020",
)

rolldown.rolldown_bundle(
    name: "relative",
    entry_names: ENTRY_NAMES,
    entries: ENTRIES,
    minify: false,
    plugins: [":relative_html"],
)

rolldown.rolldown_bundle(
    name: "script",
    entry_names: ["index"],
    entries: [":app"],
    format: "iife",
    stable_stylesheets: true,
    plugins: [":script_html"],
)

rolldown.rolldown_npm_lib(
    name: "theme",
    srcs: ["theme/theme.css"],
    package_json: "theme/package.json",
)

// Styles that only an npm package has, and an entry without any.
rolldown.rolldown_bundle(
    name: "themed",
    entry_names: ["plain", "themed"],
    entries: [":plain", ":themed_main"],
    stable_stylesheets: true,
)

rolldown.rolldown_lib(
    name: "plain",
    srcs: ["plain.ts"],
    types: ["//hot_types:hot_types"],
)

rolldown.rolldown_lib(
    name: "themed_main",
    srcs: ["themed.ts"],
    deps: [":theme"],
)

rust.test(
    name: "pages_test",
    root: "pages_test.rs",
    srcs: ["pages_test.rs"],
    edition: "2024",
    data: [":absolute", ":script", ":themed[plain.css]", ":themed[themed.css]"],
    test_env: {
        ABSOLUTE: "$(location :absolute)",
        SCRIPT: "$(location :script)",
        PLAIN_STYLESHEET: "$(location :themed[plain.css])",
        THEMED_STYLESHEET: "$(location :themed[themed.css])",
    },
)

run_cmd.run_cmd(name: "absolute_dev_cmd", target: ":absolute_dev")
run_cmd.run_cmd(name: "absolute_dev_watch_cmd", target: ":absolute_dev_watch")
run_cmd.run_cmd(name: "themed_dev_cmd", target: ":themed_dev")
run_cmd.run_cmd(name: "themed_dev_watch_cmd", target: ":themed_dev_watch")

rust.binary(
    name: "_dev_test",
    root: "dev_test.rs",
    srcs: ["dev_test.rs"],
    edition: "2024",
    flags: ["--test"],
    visibility: [],
)

run_cmd.run_cmd_test(
    name: "dev_test",
    bin: ":_dev_test",
    cmds: [":absolute_dev_cmd", ":absolute_dev_watch_cmd", ":themed_dev_cmd", ":themed_dev_watch_cmd"],
    runtime: ["shell"],
    data: [
        ":absolute_dev_cmd",
        ":absolute_dev_watch_cmd",
        ":themed_dev_cmd",
        ":themed_dev_watch_cmd",
    ],
    test_env: {
        PATH: "/usr/bin:/bin",
        ABSOLUTE_DEV: "$(location :absolute_dev_cmd)",
        ABSOLUTE_DEV_WATCH: "$(location :absolute_dev_watch_cmd)",
        THEMED_DEV: "$(location :themed_dev_cmd)",
        THEMED_DEV_WATCH: "$(location :themed_dev_watch_cmd)",
    },
)

// These need an installed browser.
rolldown.rolldown_test(
    name: "lazy_test",
    srcs: ["lazy.browser.test.ts"],
    env: "browser",
    deps: [":lazy", ":shared"],
)

rolldown.rolldown_test(
    name: "site_test",
    srcs: ["site.browser.test.ts"],
    env: "browser",
    static_names: ["absolute", "relative", "script"],
    static_files: [":absolute", ":relative", ":script"],
)
