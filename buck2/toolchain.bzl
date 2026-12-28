"""Buck2 toolchain for resolving the Rolldown runner, type checker, and Node.js runtime across a repository."""

RolldownToolchainInfo = provider(
    doc = "Resolved Rolldown runner, type checker, and Node.js runtime for Buck2 actions and tests.",
    fields = [
        "node",
        "runner",
        "typechecker",
    ],
)

def _parse_node_config(raw):
    """Splits a `[rolldown] node` config value into `(target_dep, path_str)`.

    Values containing `//` or starting with `:` bind a Buck2 executable target
    (for example `third_party//node:node`); any other non-empty string passes
    through as a command name or filesystem path.
    """
    if not raw:
        return None, "node"
    if "//" in raw or raw.startswith(":"):
        return raw, ""
    return None, raw

_DEFAULT_NODE_DEP, _DEFAULT_NODE_PATH = _parse_node_config(read_root_config("rolldown", "node", ""))

def _node_dep_attr(default_target):
    """Returns a defaulted `exec_dep` when `[rolldown] node` is a target, else an optional `exec_dep`."""
    if default_target:
        return attrs.exec_dep(providers = [RunInfo], default = default_target)
    return attrs.option(attrs.exec_dep(providers = [RunInfo]), default = None)

def _resolve_node(dep_attr, path_attr):
    """Returns the bound `RunInfo` executable target when set, otherwise a command or path string."""
    if dep_attr != None:
        return dep_attr[RunInfo]
    return path_attr or "node"

def _rolldown_toolchain_impl(ctx):
    return [
        DefaultInfo(),
        RolldownToolchainInfo(
            node = _resolve_node(ctx.attrs.node, ctx.attrs.node_path),
            runner = ctx.attrs.runner[RunInfo],
            typechecker = ctx.attrs.typechecker[RunInfo],
        ),
    ]

rolldown_toolchain = rule(
    doc = "Declares the Rolldown runner, type checker, and Node.js runtime used by rules in a workspace.",
    impl = _rolldown_toolchain_impl,
    attrs = {
        # Optional executable target (such as `third_party//node:node`), defaulting to `[rolldown] node`
        # when configured as a Buck2 target; left `None` otherwise so repos stay decoupled from `third_party`.
        "node": _node_dep_attr(_DEFAULT_NODE_DEP),
        # Command name or filesystem path used when `node` target is unset (defaults to `"node"` on PATH).
        "node_path": attrs.string(default = _DEFAULT_NODE_PATH),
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
