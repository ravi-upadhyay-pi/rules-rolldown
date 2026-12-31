"""A toolchain for checking that targets do not use its custom runner."""

load("//buck2:toolchain.bzl", "RolldownToolchainInfo")

def _stock_only_toolchain_impl(ctx):
    base = ctx.attrs.base[RolldownToolchainInfo]
    return [
        DefaultInfo(),
        RolldownToolchainInfo(
            default_tsconfig = base.default_tsconfig,
            default_typecheck = base.default_typecheck,
            node = base.node,
            # A program that does not exist only fails the actions that run it.
            runner = RunInfo(args = cmd_args("custom-runner-must-not-run")),
            stock_runner = base.stock_runner,
            typechecker = base.typechecker,
        ),
    ]

stock_only_toolchain = rule(
    doc = "`base` with a custom runner that no action can run.",
    impl = _stock_only_toolchain_impl,
    attrs = {
        "base": attrs.toolchain_dep(providers = [RolldownToolchainInfo]),
    },
    is_toolchain_rule = True,
)
