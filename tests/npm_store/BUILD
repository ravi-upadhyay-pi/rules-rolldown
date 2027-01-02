load("@weld_rules//rules/rust:defs.weld", rust)
load("//rules:defs.weld", rolldown)
load("//rules:rust_deps.weld", rust_deps)
load("//tests:staged_dir.weld", staged)

// Regenerate the store from this directory with:
//   weld run //:npm -- add react react-dom ms @demo/clock --registry registry
rust.test(
    name: "store_test",
    root: "store_test.rs",
    srcs: ["expected_store.txt", "store_test.rs"],
    edition: "2024",
    data: [":registry", "//:npm", ":tarballs", "//tests/npm_store/npm:tarballs.json"],
    test_env: {
        REGISTRY: "$(location :registry)",
        ROLLDOWN_NPM: "$(location //:npm)",
        STORE_INDEX_FILE: "$(location //tests/npm_store/npm:tarballs.json)",
        TARBALLS: "$(location :tarballs)",
    },
    deps: rust_deps.crates(["serde_json", "tempfile"]),
)

staged.staged_dir(
    name: "registry",
    srcs: glob(["registry/**"]),
)

// The store's own targets, because `npm/` is a separate package.
staged.staged_dir(
    name: "tarballs",
    strip_prefix: "tests/npm_store/npm/",
    srcs: [
        "//tests/npm_store/npm:registry__clock-1.2.0.tgz",
        "//tests/npm_store/npm:registry__ms-2.1.3.tgz",
        "//tests/npm_store/npm:registry__ms-3.0.0.tgz",
        "//tests/npm_store/npm:registry__react-19.1.0.tgz",
        "//tests/npm_store/npm:registry__react-dom-19.1.0.tgz",
        "//tests/npm_store/npm:registry__scheduler-0.26.0.tgz",
    ],
)

rolldown.rolldown_test(
    name: "bundle_test",
    srcs: ["app.test.tsx"],
    env: "node",
    // The packages in this store have no types.
    typecheck: false,
    deps: [
        "//tests/npm_store/npm/ms/3.0.0:ms",
        "//tests/npm_store/npm/react/19.1.0:react",
        "//tests/npm_store/npm/react-dom/19.1.0:react-dom",
        "//tests/npm_store/npm/scopes/demo/clock/1.2.0:clock",
    ],
)
