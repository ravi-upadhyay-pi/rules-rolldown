load("@third_party//rust_rules:defs.bzl", "rust_test")
load(
    "//:defs.bzl",
    "chunk_group",
    "code_splitting",
    "filenames",
    "html_plugin",
    "minify_options",
    "rolldown_bundle",
    "rolldown_lib",
    "rolldown_test",
    "tsconfig",
)

tsconfig(
    name = "dom",
    lib = [
        "esnext",
        "dom",
    ],
)

rolldown_lib(
    name = "main",
    srcs = [
        "main.ts",
        "size.ts",
    ],
    exports = {".": "main.ts"},
    tsconfig = ":dom",
    types = [
        "//examples/basic_app:@types__node",
        "//examples/basic_app:@types__react",
    ],
    deps = ["//examples/basic_app:react"],
)

html_plugin(name = "html")

# Every default of a production bundle for browsers.
rolldown_bundle(
    name = "defaults",
    entry = ":main",
)

rolldown_bundle(
    name = "readable",
    entry = ":main",
    minify = False,
    sourcemap = "file",
)

rolldown_bundle(
    name = "node",
    entry = ":main",
    format = "cjs",
    platform = "node",
)

rolldown_bundle(
    name = "split",
    code_splitting = code_splitting([chunk_group(
        "vendor",
        packages = ["react"],
    )]),
    entries = {"app": ":main"},
    filenames = filenames(
        chunk = "js/[name]-[hash:6].js",
        entry = "js/[name].js",
    ),
    minify = minify_options(drop_console = True),
    plugins = [":html"],
    sourcemap = "hidden",
)

rolldown_lib(
    name = "split_entry",
    srcs = [
        "helper.ts",
        "split_entry.ts",
    ],
    exports = {".": "split_entry.ts"},
    tsconfig = ":dom",
)

rolldown_bundle(
    name = "split_files",
    code_splitting = code_splitting(
        [chunk_group(
            "helper",
            files = ["tests/output/helper.ts"],
        )],
        min_size = 0,
    ),
    entry = ":split_entry",
)

rolldown_lib(
    name = "icon",
    srcs = [
        "icon.svg",
        "icon.ts",
        "spaced.svg",
    ],
    exports = {".": "icon.ts"},
    module_types = {".svg": "dataurl"},
)

# Needs an installed browser.
rolldown_test(
    name = "icon_test",
    srcs = ["icon.browser.test.ts"],
    env = "browser",
    deps = [":icon"],
)

rust_test(
    name = "output_test",
    srcs = ["output_test.rs"],
    crate_root = "output_test.rs",
    edition = "2024",
    env = {
        "DEFAULTS": "$(location :defaults[defaults.mjs])",
        "NODE": "$(location :node[node.cjs])",
        "PAGE": "$(location :split[index.html])",
        "READABLE": "$(location :readable[readable.mjs])",
        "READABLE_MAP": "$(location :readable[readable.mjs.map])",
        "SPLIT": "$(location :split)",
        "SPLIT_FILES": "$(location :split_files)",
    },
)
