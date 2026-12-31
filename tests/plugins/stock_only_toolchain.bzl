"""A toolchain for checking that targets do not use its custom runner."""

load("//buck2:toolchain.bzl", "RolldownToolchainInfo")

def _stock_only_toolchain_impl(ctx):
    base = ctx.attrs.base[RolldownToolchainInfo]
    runner = ctx.actions.declare_output("runner")
    ctx.actions.run(["false", runner.as_output()], category = "unbuildable_runner")
    return [
        DefaultInfo(),
        RolldownToolchainInfo(
            default_tsconfig = base.default_tsconfig,
            default_typecheck = base.default_typecheck,
            node = base.node,
            runner = RunInfo(args = cmd_args(runner)),
            stock_runner = base.stock_runner,
            typechecker = base.typechecker,
        ),
    ]

stock_only_toolchain = rule(
    doc = "`base` with a custom runner that cannot be built.",
    impl = _stock_only_toolchain_impl,
    attrs = {
        "base": attrs.toolchain_dep(providers = [RolldownToolchainInfo]),
    },
    is_toolchain_rule = True,
)
