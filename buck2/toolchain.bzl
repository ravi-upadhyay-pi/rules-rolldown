"""Buck2 toolchain for resolving the Rolldown runner and type checker across a repository."""

RolldownToolchainInfo = provider(
    doc = "Resolved Rolldown runner and type checker executables for Buck2 actions.",
    fields = [
        "runner",
        "typechecker",
    ],
)

def _rolldown_toolchain_impl(ctx):
    return [
        DefaultInfo(),
        RolldownToolchainInfo(
            runner = ctx.attrs.runner[RunInfo],
            typechecker = ctx.attrs.typechecker[RunInfo],
        ),
    ]

rolldown_toolchain = rule(
    doc = "Declares the Rolldown runner and type checker used by rules in a workspace.",
    impl = _rolldown_toolchain_impl,
    attrs = {
        "runner": attrs.exec_dep(providers = [RunInfo]),
        # Default to the embedded type checker so custom plugin toolchains inherit it automatically.
        # Buck2 builds exec deps lazily: the type checker only compiles when a library enables it.
        "typechecker": attrs.exec_dep(
            providers = [RunInfo],
            default = "//crates:rolldown-typecheck",
        ),
    },
    is_toolchain_rule = True,
)

def rolldown_toolchain_dep():
    """Toolchain dependency resolved from `[rolldown] toolchain`, defaulting to the stock toolchain."""
    return attrs.toolchain_dep(
        default = read_root_config("rolldown", "toolchain") or "//buck2:rolldown",
        providers = [RolldownToolchainInfo],
    )
