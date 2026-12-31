load("//:defs.bzl", "rolldown_npm_lib", "rolldown_test")

http_archive(
    name = "scheduler-0.28.0.tgz",
    sha256 = "302995d590e3c0a11eeb40d1d0f299c1df1800135d599d85cdd5faeb614f32d6",
    size_bytes = 10011,
    strip_prefix = "package",
    urls = ["https://registry.npmjs.org/scheduler/-/scheduler-0.28.0.tgz"],
)

rolldown_npm_lib(
    name = "scheduler",
    src = ":scheduler-0.28.0.tgz",
)

rolldown_test(
    name = "download_test",
    srcs = ["download.test.ts"],
    env = "node",
    # `scheduler` has no types.
    typecheck = False,
    deps = [":scheduler"],
)
