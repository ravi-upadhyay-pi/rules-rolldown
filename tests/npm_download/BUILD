load("@weld_rules//rules/npm:defs.weld", npm)
load("//rules:defs.weld", rolldown)

npm.npm_package(
    name: "scheduler_pkg",
    pkg_name: "scheduler",
    version: "0.28.0",
    url: "https://registry.npmjs.org/scheduler/-/scheduler-0.28.0.tgz",
    sha256: "302995d590e3c0a11eeb40d1d0f299c1df1800135d599d85cdd5faeb614f32d6",
    size_bytes: 10011,
    visibility: ["//tests/npm_download/..."],
)

rolldown.rolldown_npm_lib(
    name: "scheduler",
    pkg: ":scheduler_pkg",
)

rolldown.rolldown_test(
    name: "download_test",
    srcs: ["download.test.ts"],
    env: "node",
    // `scheduler` has no types.
    typecheck: false,
    deps: [":scheduler"],
)
