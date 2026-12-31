load("//:defs.bzl", "rolldown_test", "tsconfig")

# Node has `WebAssembly`, but only `dom` declares it.
tsconfig(
    name = "tsconfig",
    lib = [
        "esnext",
        "dom",
    ],
)

rolldown_test(
    name = "node_test",
    srcs = ["node.test.ts"],
    env = "node",
    static_files = {
        "add.wasm": "add.wasm",
        "img/pixel.webp": "img/pixel.webp",
    },
    tsconfig = ":tsconfig",
    types = ["//examples/basic_app:@types__node"],
)

rolldown_test(
    name = "happy_dom_test",
    srcs = ["node.test.ts"],
    env = "happy-dom",
    static_files = {
        "add.wasm": "add.wasm",
        "img/pixel.webp": "img/pixel.webp",
    },
    types = ["//examples/basic_app:@types__node"],
)

# Needs an installed browser.
rolldown_test(
    name = "browser_test",
    srcs = ["browser.test.ts"],
    env = "browser",
    static_files = {
        "add.wasm": "add.wasm",
        "img/pixel.webp": "img/pixel.webp",
    },
)
