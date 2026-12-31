load("@third_party//rust_rules:defs.bzl", "rust_test")
load(
    "//:defs.bzl",
    "filenames",
    "html_page",
    "html_plugin",
    "rolldown_bundle",
    "rolldown_lib",
    "rolldown_npm_lib",
    "rolldown_test",
)

[
    rolldown_lib(
        name = name,
        srcs = [
            name + ".css",
            name + ".ts",
        ],
        exports = {".": name + ".ts"},
        platforms = ["browser"],
        deps = [":shared"],
    )
    for name in [
        "admin",
        "lazy",
    ]
]

rolldown_lib(
    name = "app",
    srcs = [
        "app.css",
        "app.ts",
    ],
    exports = {".": "app.ts"},
    platforms = ["browser"],
    prebundle = True,
    deps = [
        ":lazy",
        ":shared",
    ],
)

rolldown_lib(
    name = "shared",
    srcs = [
        "dot.svg",
        "shared.css",
        "shared.ts",
    ],
    exports = {".": "shared.ts"},
    platforms = ["browser"],
)

_ENTRIES = {
    "app": ":app",
    "pages/admin": ":admin",
}

_PAGES = {
    "admin/index.html": html_page(
        entries = ["pages/admin"],
        template = "admin.html",
    ),
    "index.html": html_page(
        title = "Shop",
        entries = ["app"],
    ),
}

html_plugin(
    name = "absolute_html",
    pages = _PAGES,
    public_path = "/absolute",
)

html_plugin(
    name = "relative_html",
    pages = _PAGES,
    public_path = "./",
)

html_plugin(
    name = "script_html",
    public_path = "./",
)

# Everything is in a directory of its own, so wrong URLs lead nowhere.
rolldown_bundle(
    name = "absolute",
    entries = _ENTRIES,
    filenames = filenames(
        asset = "media/[name]-[hash][extname]",
        chunk = "js/parts/[hash].js",
        entry = "js/[name].js",
        stylesheet = "css/[name]-[hash].css",
        stylesheet_chunk = "css/parts/[name]-[hash:6].css",
    ),
    plugins = [":absolute_html"],
    sourcemap = True,
    target = "es2020",
)

rolldown_bundle(
    name = "relative",
    entries = _ENTRIES,
    minify = False,
    plugins = [":relative_html"],
)

rolldown_bundle(
    name = "script",
    entries = {"index": ":app"},
    format = "iife",
    stable_stylesheets = True,
    plugins = [":script_html"],
)

rolldown_npm_lib(
    name = "theme",
    srcs = ["theme/theme.css"],
    package_json = "theme/package.json",
)

# Styles that only an npm package has, and an entry without any.
rolldown_bundle(
    name = "themed",
    entries = {
        "plain": ":plain",
        "themed": ":themed_main",
    },
    stable_stylesheets = True,
)

rolldown_lib(
    name = "plain",
    srcs = ["plain.ts"],
    types = ["//hot_types:hot_types"],
)

rolldown_lib(
    name = "themed_main",
    srcs = ["themed.ts"],
    deps = [":theme"],
)

rust_test(
    name = "pages_test",
    srcs = ["pages_test.rs"],
    crate_root = "pages_test.rs",
    edition = "2024",
    env = {
        "ABSOLUTE": "$(location :absolute)",
        "SCRIPT": "$(location :script)",
        "PLAIN_STYLESHEET": "$(location :themed[plain.css])",
        "THEMED_STYLESHEET": "$(location :themed[themed.css])",
    },
)

rust_test(
    name = "dev_test",
    srcs = ["dev_test.rs"],
    crate_root = "dev_test.rs",
    edition = "2024",
    env = {
        "ABSOLUTE_DEV": "$(exe :absolute_dev)",
        "ABSOLUTE_DEV_WATCH": "$(exe :absolute_dev_watch)",
        "THEMED_DEV": "$(exe :themed_dev)",
        "THEMED_DEV_WATCH": "$(exe :themed_dev_watch)",
    },
)

# These need an installed browser.
rolldown_test(
    name = "lazy_test",
    srcs = ["lazy.browser.test.ts"],
    env = "browser",
    deps = [
        ":lazy",
        ":shared",
    ],
)

rolldown_test(
    name = "site_test",
    srcs = ["site.browser.test.ts"],
    env = "browser",
    static_files = {
        "absolute": ":absolute",
        "relative": ":relative",
        "script": ":script",
    },
)
