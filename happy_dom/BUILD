load("@weld_rules//rules/npm:defs.weld", npm)
load("//rules:defs.weld", rolldown)

npm.npm_package(
    name: "undici-types_pkg",
    pkg_name: "undici-types",
    version: "8.9.0",
    url: "https://registry.npmjs.org/undici-types/-/undici-types-8.9.0.tgz",
    sha256: "3a587851ccbf1021b20eac8a38eb819d7e2a1ab77aa477cb24cae5473a3e78c6",
    size_bytes: 29764,
    visibility: ["//happy_dom/..."],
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

rolldown.rolldown_npm_lib(
    name: "@types__node",
    pkg: ":@types__node_pkg",
    visibility: ["PUBLIC"],
)

npm.npm_package(
    name: "@types__whatwg-mimetype_pkg",
    pkg_name: "@types/whatwg-mimetype",
    version: "3.0.2",
    url: "https://registry.npmjs.org/@types/whatwg-mimetype/-/whatwg-mimetype-3.0.2.tgz",
    sha256: "db212b8ed3c2dbf77fb0c0f129de9b90aa1053b8e640cedb76c9e154fa46f3d3",
    size_bytes: 3053,
    strip_prefix: "whatwg-mimetype",
    visibility: ["//happy_dom/..."],
)

npm.npm_package(
    name: "@types__ws_pkg",
    pkg_name: "@types/ws",
    version: "8.18.2",
    url: "https://registry.npmjs.org/@types/ws/-/ws-8.18.2.tgz",
    sha256: "9d774304de5397f58da47b31f68b69cf0ff84ef7b1087cf4fea27729f8db83fe",
    size_bytes: 6029,
    strip_prefix: "ws",
    deps: [":@types__node_pkg"],
    visibility: ["//happy_dom/..."],
)

npm.npm_package(
    name: "buffer-image-size_pkg",
    pkg_name: "buffer-image-size",
    version: "0.6.4",
    url: "https://registry.npmjs.org/buffer-image-size/-/buffer-image-size-0.6.4.tgz",
    sha256: "f73cfcb821a2cede2090673c1b533ec18fc8f82afd4e6006ffe538086abb4a2e",
    size_bytes: 6238,
    deps: [":@types__node_pkg"],
    visibility: ["//happy_dom/..."],
)

npm.npm_package(
    name: "entities_pkg",
    pkg_name: "entities",
    version: "7.0.1",
    url: "https://registry.npmjs.org/entities/-/entities-7.0.1.tgz",
    sha256: "554b7e2a79fa9eda0439714011fa42d77c6829842faa91e022070015bfd483a0",
    size_bytes: 113587,
    visibility: ["//happy_dom/..."],
)

npm.npm_package(
    name: "whatwg-mimetype_pkg",
    pkg_name: "whatwg-mimetype",
    version: "3.0.0",
    url: "https://registry.npmjs.org/whatwg-mimetype/-/whatwg-mimetype-3.0.0.tgz",
    sha256: "20a19c2f06097c0dfb55be422996fdc3fb2ff20bb39628621700a39a7f7b17eb",
    size_bytes: 5309,
    visibility: ["//happy_dom/..."],
)

npm.npm_package(
    name: "ws_pkg",
    pkg_name: "ws",
    version: "8.23.4",
    url: "https://registry.npmjs.org/ws/-/ws-8.23.4.tgz",
    sha256: "59990f8b4b3109a7ad3ce00796bf5bfc59a87e2897e9d104b799e0517339ac76",
    size_bytes: 36752,
    visibility: ["//happy_dom/..."],
)

npm.npm_package(
    name: "happy-dom_pkg",
    pkg_name: "happy-dom",
    version: "20.14.6",
    url: "https://registry.npmjs.org/happy-dom/-/happy-dom-20.14.6.tgz",
    sha256: "86d93dcc500c64adedf8818b7140d0b0d28fab67ababf8379b0f242b631984ad",
    size_bytes: 1379393,
    deps: [
        ":@types__node_pkg",
        ":@types__whatwg-mimetype_pkg",
        ":@types__ws_pkg",
        ":buffer-image-size_pkg",
        ":entities_pkg",
        ":whatwg-mimetype_pkg",
        ":ws_pkg",
    ],
    visibility: ["PUBLIC"],
)

rolldown.rolldown_npm_lib(
    name: "happy-dom",
    pkg: ":happy-dom_pkg",
    visibility: ["PUBLIC"],
)

rolldown.rolldown_bundle(
    name: "happy_dom",
    entry: ":run",
    platform: "node",
    tc: "@rules_rolldown//rules:rolldown",
    visibility: ["PUBLIC"],
)

rolldown.rolldown_lib(
    name: "run",
    srcs: ["run.ts"],
    platforms: ["node"],
    tsconfig: ":tsconfig",
    types: [":@types__node"],
    deps: [":happy-dom"],
    tc: "@rules_rolldown//rules:rolldown",
)

rolldown.tsconfig(
    name: "tsconfig",
    lib: ["esnext", "dom"],
)

rolldown.npm_lock_test(
    name: "npm_lock_test",
    generated: "npm_lock.json",
    lockfile: "package-lock.json",
)
