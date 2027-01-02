load("@weld_rules//rules/npm:defs.weld", npm)
load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:defs.weld", rolldown)
load("//rules:rust_deps.weld", rust_deps)

npm.npm_package(
    name: "csstype_pkg",
    pkg_name: "csstype",
    version: "3.2.4",
    url: "https://registry.npmjs.org/csstype/-/csstype-3.2.4.tgz",
    sha256: "398d2fefbbc0ccab66ae4d66b0398cc936f8c4647c06b7e6d423f0d2570e45fc",
    size_bytes: 146990,
    visibility: ["//examples/basic_app/..."],
)

npm.npm_package(
    name: "undici-types_pkg",
    pkg_name: "undici-types",
    version: "8.9.0",
    url: "https://registry.npmjs.org/undici-types/-/undici-types-8.9.0.tgz",
    sha256: "3a587851ccbf1021b20eac8a38eb819d7e2a1ab77aa477cb24cae5473a3e78c6",
    size_bytes: 29764,
    visibility: ["//examples/basic_app/..."],
)

npm.npm_package(
    name: "@types__node_pkg",
    pkg_name: "@types/node",
    version: "26.6.12",
    url: "https://registry.npmjs.org/@types/node/-/node-26.6.12.tgz",
    sha256: "6f95258fb2191ed1bd8b5c4e5408e90493e21d33458e14223328612bb2dd7cc2",
    size_bytes: 480435,
    strip_prefix: "node",
    deps: [":undici-types_pkg"],
    visibility: ["PUBLIC"],
)

npm.npm_package(
    name: "@types__react_pkg",
    pkg_name: "@types/react",
    version: "19.3.4",
    url: "https://registry.npmjs.org/@types/react/-/react-19.3.4.tgz",
    sha256: "861a18d5dfde39cfa5b0c8bc184b856f17f328a51845d614e3ce784a8bedbd0a",
    size_bytes: 77948,
    strip_prefix: "react",
    deps: [":csstype_pkg"],
    visibility: ["PUBLIC"],
)

npm.npm_package(
    name: "@types__react-dom_pkg",
    pkg_name: "@types/react-dom",
    version: "19.3.0",
    url: "https://registry.npmjs.org/@types/react-dom/-/react-dom-19.3.0.tgz",
    sha256: "0782e1cd4af4a6a030843235a48e55dc690c36f9428b0b672dc53350806dcf21",
    size_bytes: 8185,
    strip_prefix: "react-dom",
    deps: [":@types__react_pkg"],
    visibility: ["PUBLIC"],
)

npm.npm_package(
    name: "react_pkg",
    pkg_name: "react",
    version: "19.3.1",
    url: "https://registry.npmjs.org/react/-/react-19.3.1.tgz",
    sha256: "56936913918dcf1f7a6fe58784e79df54b18200a88655ce809cf5e9c4ef871aa",
    size_bytes: 26394,
    visibility: ["PUBLIC"],
)

npm.npm_package(
    name: "scheduler_pkg",
    pkg_name: "scheduler",
    version: "0.28.0",
    url: "https://registry.npmjs.org/scheduler/-/scheduler-0.28.0.tgz",
    sha256: "302995d590e3c0a11eeb40d1d0f299c1df1800135d599d85cdd5faeb614f32d6",
    size_bytes: 10011,
    visibility: ["//examples/basic_app/..."],
)

npm.npm_package(
    name: "react-dom_pkg",
    pkg_name: "react-dom",
    version: "19.3.1",
    url: "https://registry.npmjs.org/react-dom/-/react-dom-19.3.1.tgz",
    sha256: "8b49975821eec6311e00d2b3f4b8337923253c876517388a33f9839c61ab262e",
    size_bytes: 1410652,
    deps: [":react_pkg", ":scheduler_pkg"],
    visibility: ["PUBLIC"],
)

rolldown.rolldown_npm_lib(name: "@types__node", pkg: ":@types__node_pkg", visibility: ["PUBLIC"])
rolldown.rolldown_npm_lib(name: "@types__react", pkg: ":@types__react_pkg", visibility: ["PUBLIC"])
rolldown.rolldown_npm_lib(name: "@types__react-dom", pkg: ":@types__react-dom_pkg", visibility: ["PUBLIC"])
rolldown.rolldown_npm_lib(name: "react", pkg: ":react_pkg", visibility: ["PUBLIC"])
rolldown.rolldown_npm_lib(name: "react-dom", pkg: ":react-dom_pkg", visibility: ["PUBLIC"])

rolldown.npm_lock_test(
    name: "npm_lock_test",
    generated: "npm_lock.json",
    lockfile: "pnpm-lock.yaml",
)

// The entry library. A bundle has no sources of its own.
rolldown.rolldown_lib(
    name: "main",
    srcs: ["app/main.tsx"],
    platforms: ["browser"],
    types: [":@types__react-dom"],
    deps: [":ui", ":react", ":react-dom"],
)

// Compiled and cached on its own; editing `:greeting` or React does not recompile it.
rolldown.rolldown_lib(
    name: "ui",
    srcs: [
        "ui/button.css",
        "ui/button.tsx",
        "ui/counter.ts",
        "ui/icon.svg",
        "ui/translate.ts",
    ],
    bundle_imports: ["virtual:messages"],
    exports: { ".": "ui/button.tsx" },
    module_name: "@app/ui",
    plugins: [":messages"],
    prebundle: true,
    types: [":@types__react"],
    deps: [":greeting", ":react"],
)

// A checked-out npm repository, used as is.
rolldown.rolldown_npm_lib(
    name: "greeting",
    srcs: glob(["third_party/greeting/**"]),
    package_json: "third_party/greeting/package.json",
)

rolldown.html_plugin(
    name: "html",
    title: "rules-rolldown example",
)

rolldown.banner_plugin(
    name: "license",
    text: "/* rules-rolldown example, MIT license */",
)

// Also `weld run //examples/basic_app:app_dev_watch`.
rolldown.rolldown_bundle(
    name: "app",
    entry: ":main",
    plugins: [":html", ":license", ":messages"],
    sourcemap: true,
    target: "es2020",
    visibility: ["//tests/..."],
)

const PLUGIN_DEPS = rust_deps.crates([
    "oxc_allocator", "oxc_ast", "oxc_ast_visit", "oxc_parser", "oxc_span",
])

// This app's own plugin: collects messages from libraries and provides them to the bundle.
rolldown.rolldown_plugin(
    name: "messages",
    srcs: ["messages_plugin/lib.rs"],
    scope: "both",
    typings: ["messages_plugin/messages.d.ts"],
    virtual_modules: ["virtual:messages"],
    deps: PLUGIN_DEPS,
)

// A second plugin from the same crate, with a file as its option.
rolldown.rolldown_plugin(
    name: "spanish",
    default_input_names: ["translations"],
    default_inputs: ["ui/spanish.json"],
    impl_target: ":messages_lib",
    plugin_name: "translate",
)

// Options of every target that does not set its own.
rolldown.tsconfig(
    name: "tsconfig",
    no_unchecked_indexed_access: true,
)

// Registered in root BUILD `repo(toolchains: [...])`, so every target can attach these plugins.
rolldown.rolldown_toolchain(
    name: "toolchain",
    default_tsconfig: ":tsconfig",
    node: "@third_party//node:node",
    plugins: [":messages", ":spanish"],
    visibility: ["PUBLIC"],
)

const TEST_TYPES = [":@types__node", ":@types__react", ":@types__react-dom"]

rolldown.rolldown_test(
    name: "ui_test",
    srcs: ["ui/button.test.tsx"],
    associates: [":ui"],
    force_raw: false,
    plugins: [":messages"],
    types: TEST_TYPES,
    deps: [":react", ":react-dom"],
)

rolldown.rolldown_test(
    name: "ui_test_raw",
    srcs: ["ui/button.test.tsx"],
    associates: [":ui"],
    force_raw: true,
    plugins: [":messages"],
    types: TEST_TYPES,
    deps: [":react", ":react-dom"],
)

rolldown.rolldown_test(
    name: "server_test",
    srcs: ["app/server.test.tsx"],
    env: "node",
    mode: "production",
    plugins: [":messages"],
    types: TEST_TYPES,
    deps: [":ui", ":react", ":react-dom"],
)

// Needs an installed browser: `weld run //examples/basic_app:browser_test`.
rolldown.rolldown_test(
    name: "browser_test",
    srcs: ["ui/button.browser.test.tsx"],
    env: "browser",
    plugins: [":messages"],
    screenshot: true,
    types: TEST_TYPES,
    deps: [":ui", ":react", ":react-dom"],
)

// The plugin changes the test's own source, writing translations over its `t("...")` calls.
rolldown.rolldown_test(
    name: "translated_node_test",
    srcs: ["ui/translated.test.tsx"],
    env: "node",
    plugins: [":spanish"],
)

rolldown.rolldown_test(
    name: "translated_happy_dom_test",
    srcs: ["ui/translated.test.tsx"],
    env: "happy-dom",
    plugins: [":spanish"],
)

rolldown.rolldown_test(
    name: "translated_browser_test",
    srcs: ["ui/translated.test.tsx"],
    env: "browser",
    plugins: [":spanish"],
)

// `:spanish` changes the test's own source, and `:messages` provides a module that `:ui` imports.
rolldown.rolldown_test(
    name: "combined_plugins_test",
    srcs: ["ui/combined.test.tsx"],
    env: "node",
    plugins: [":messages", ":spanish"],
    types: TEST_TYPES,
    deps: [":ui", ":react", ":react-dom"],
)

rust.test(
    name: "messages_plugin_test",
    root: "messages_plugin/lib.rs",
    srcs: ["messages_plugin/lib.rs"],
    edition: "2024",
    deps: rolldown.plugin_deps(PLUGIN_DEPS),
)
