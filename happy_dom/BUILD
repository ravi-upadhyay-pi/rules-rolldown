load("//:defs.bzl", "npm_lock_test", "npm_packages", "rolldown_bundle", "rolldown_lib", "tsconfig")
load(":npm_lock.json", lock = "value")

rolldown_bundle(
    name = "happy_dom",
    _toolchain = "@rules_rolldown//rules:rolldown",
    entry = ":run",
    platform = "node",
    visibility = ["PUBLIC"],
)

rolldown_lib(
    name = "run",
    srcs = ["run.ts"],
    _toolchain = "@rules_rolldown//rules:rolldown",
    platforms = ["node"],
    tsconfig = ":tsconfig",
    types = [":@types__node"],
    deps = [":happy-dom"],
)

tsconfig(
    name = "tsconfig",
    lib = [
        "esnext",
        "dom",
    ],
)

npm_packages(lock)

npm_lock_test(
    name = "npm_lock_test",
    generated = "npm_lock.json",
    lockfile = "package-lock.json",
)
