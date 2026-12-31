load("//:defs.bzl", "rolldown_npm_lib", "rolldown_test")
load(":write_file.bzl", "write_file")

write_file(
    name = "gen_src_js",
    out = "gen_src/index.js",
    content = ['export const src = "from generated src";'],
)

write_file(
    name = "gen_src_dts",
    out = "gen_src/index.d.ts",
    content = ["export const src: string;"],
)

write_file(
    name = "gen_manifest_json",
    out = "gen_manifest/package.json",
    content = [
        "{",
        '  "name": "gen_manifest",',
        '  "type": "module",',
        '  "main": "index.js",',
        '  "types": "index.d.ts"',
        "}",
    ],
)

rolldown_npm_lib(
    name = "gen_src",
    srcs = [
        ":gen_src_dts",
        ":gen_src_js",
    ],
    package_json = "gen_src/package.json",
)

rolldown_npm_lib(
    name = "gen_manifest",
    srcs = [
        "gen_manifest/index.d.ts",
        "gen_manifest/index.js",
    ],
    package_json = ":gen_manifest_json",
)

rolldown_test(
    name = "mixed_test",
    srcs = ["mixed.test.ts"],
    env = "node",
    deps = [
        ":gen_manifest",
        ":gen_src",
    ],
)
