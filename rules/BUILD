load("//rules:toolchain.bzl", "rolldown_toolchain")

# Default toolchain backed by the stock runner (banner and html plugins only) and embedded type checker.
rolldown_toolchain(
    name = "rolldown",
    typechecker = "//typecheck:rolldown-typecheck",
    visibility = ["PUBLIC"],
)
