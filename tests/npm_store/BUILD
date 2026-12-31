load("@third_party//rust_rules:defs.bzl", "rust_test")
load("//:defs.bzl", "rolldown_test")
load("//tests:staged_dir.bzl", "staged_dir")
load("//tests/npm_store/npm:tarballs.json", store_index = "value")
load("//rules:npm.bzl", "npm_target_name")
load("//rules:rust_deps.bzl", "rust_deps")

# Regenerate the store from this directory with:
#   weld run //:npm -- add react react-dom ms @demo/clock --registry registry
rust_test(
    name = "store_test",
    srcs = [
        "expected_store.txt",
        "store_test.rs",
    ],
    crate_root = "store_test.rs",
    edition = "2024",
    env = {
        "REGISTRY": "$(location :registry)",
        "ROLLDOWN_NPM": "$(location //:npm)",
        "STORE_INDEX": json.encode(store_index),
        "TARBALLS": "$(location :tarballs)",
    },
    deps = rust_deps("serde_json", "tempfile"),
)

staged_dir(
    name = "registry",
    srcs = glob(["registry/**"]),
)

# The store's own targets, because `npm/` is a separate package.
staged_dir(
    name = "tarballs",
    srcs = [
        "//tests/npm_store/npm:" + npm_target_name(package["url"].removeprefix("file:"))
        for package in store_index["packages"].values()
    ],
)

rolldown_test(
    name = "bundle_test",
    srcs = ["app.test.tsx"],
    env = "node",
    # The packages in this store have no types.
    typecheck = False,
    deps = [
        "//tests/npm_store/npm/ms/3.0.0:ms",
        "//tests/npm_store/npm/react/19.1.0:react",
        "//tests/npm_store/npm/react-dom/19.1.0:react-dom",
        "//tests/npm_store/npm/scopes/demo/clock/1.2.0:clock",
    ],
)
