load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:defs.weld", rolldown)

rolldown.tsconfig(
    name: "dom",
    lib: ["esnext", "dom"],
)

rolldown.rolldown_lib(
    name: "main",
    srcs: ["main.ts", "size.ts"],
    exports: { ".": "main.ts" },
    tsconfig: ":dom",
    types: ["//examples/basic_app:@types__node", "//examples/basic_app:@types__react"],
    deps: ["//examples/basic_app:react"],
)

rolldown.html_plugin(name: "html")

// Every default of a production bundle for browsers.
rolldown.rolldown_bundle(
    name: "defaults",
    entry: ":main",
)

rolldown.rolldown_bundle(
    name: "readable",
    entry: ":main",
    minify: false,
    sourcemap: "file",
)

rolldown.rolldown_bundle(
    name: "node",
    entry: ":main",
    format: "cjs",
    platform: "node",
)

rolldown.rolldown_bundle(
    name: "split",
    code_splitting: rolldown.code_splitting([rolldown.chunk_group("vendor", packages: ["react"])]),
    entry_names: ["app"],
    entries: [":main"],
    filenames: rolldown.filenames(chunk: "js/[name]-[hash:6].js", entry: "js/[name].js"),
    minify: rolldown.minify_options(drop_console: true),
    plugins: [":html"],
    sourcemap: "hidden",
)

rolldown.rolldown_lib(
    name: "split_entry",
    srcs: ["helper.ts", "split_entry.ts"],
    exports: { ".": "split_entry.ts" },
    tsconfig: ":dom",
)

rolldown.rolldown_bundle(
    name: "split_files",
    code_splitting: rolldown.code_splitting(
        [rolldown.chunk_group("helper", files: ["tests/output/helper.ts"])],
        min_size: 0,
    ),
    entry: ":split_entry",
)

rolldown.rolldown_lib(
    name: "icon",
    srcs: ["icon.svg", "icon.ts", "spaced.svg"],
    exports: { ".": "icon.ts" },
    module_types: { ".svg": "dataurl" },
)

// Needs an installed browser.
rolldown.rolldown_test(
    name: "icon_test",
    srcs: ["icon.browser.test.ts"],
    env: "browser",
    deps: [":icon"],
)

rust.test(
    name: "output_test",
    root: "output_test.rs",
    srcs: ["output_test.rs"],
    edition: "2024",
    data: [
        ":defaults[defaults.mjs]",
        ":node[node.cjs]",
        ":split[index.html]",
        ":readable[readable.mjs]",
        ":readable[readable.mjs.map]",
        ":split",
        ":split_files",
    ],
    test_env: {
        DEFAULTS: "$(location :defaults[defaults.mjs])",
        NODE: "$(location :node[node.cjs])",
        PAGE: "$(location :split[index.html])",
        READABLE: "$(location :readable[readable.mjs])",
        READABLE_MAP: "$(location :readable[readable.mjs.map])",
        SPLIT: "$(location :split)",
        SPLIT_FILES: "$(location :split_files)",
    },
)
