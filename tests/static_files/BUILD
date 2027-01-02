load("//rules:defs.weld", rolldown)

// Node has `WebAssembly`, but only `dom` declares it.
rolldown.tsconfig(
    name: "tsconfig",
    lib: ["esnext", "dom"],
)

rolldown.rolldown_test(
    name: "node_test",
    srcs: ["node.test.ts"],
    env: "node",
    static_names: ["add.wasm", "img/pixel.webp"],
    static_files: ["add.wasm", "img/pixel.webp"],
    tsconfig: ":tsconfig",
    types: ["//examples/basic_app:@types__node"],
)

rolldown.rolldown_test(
    name: "happy_dom_test",
    srcs: ["node.test.ts"],
    env: "happy-dom",
    static_names: ["add.wasm", "img/pixel.webp"],
    static_files: ["add.wasm", "img/pixel.webp"],
    types: ["//examples/basic_app:@types__node"],
)

// Needs an installed browser.
rolldown.rolldown_test(
    name: "browser_test",
    srcs: ["browser.test.ts"],
    env: "browser",
    static_names: ["add.wasm", "img/pixel.webp"],
    static_files: ["add.wasm", "img/pixel.webp"],
)
