"""Weld toolchain for resolving the Rolldown runner, type checker, and Node.js runtime across a repository."""

load("//rules:providers.bzl", "TsConfigInfo")
load("//rules:runner.bzl", "rolldown_runner")

DEFAULT_PATH = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"

RolldownToolchainInfo = provider(
    doc = "Resolved Rolldown runner, type checker, Node.js runtime, and defaults for libraries and tests.",
    fields = [
        "default_tsconfig",
        "default_typecheck",
        "node",
        # Contains the workspace's own plugins.
        "runner",
        # Contains only the built-in plugins, so it stays the same when the others change.
        "stock_runner",
        "typechecker",
    ],
)

def validate_repo_qualified_target(key, value):
    """Returns an error string unless `value` is a repo-qualified Weld target (e.g. `@my_app//pkg:target`)."""
    if not value.startswith("@"):
        return "`{}` must be a repo-qualified Weld target (e.g. `@my_app//pkg:target` or `@third_party//node:node`), got `{}`".format(key, value)
    sep = value.find("//")
    repo = value[1:sep] if sep >= 0 else ""
    has_whitespace = " " in repo or "\t" in repo or "\n" in repo or "\r" in repo
    if sep < 0 or not repo or "@" in repo or "/" in repo or ":" in repo or has_whitespace or not value[sep + 2:]:
        return "`{}` must be a repo-qualified Weld target (e.g. `@my_app//pkg:target` or `@third_party//node:node`), got `{}`".format(key, value)
    return None

def parse_node_config(raw):
    """Splits a `config["rolldown"]["node"]` config value into `(target_dep, path_str)`.

    Weld targets (starting with `@`, `//`, or `:`, or containing `//` without a leading `/`)
    must be repo-qualified; plain command names and POSIX paths (including paths with
    doubled slashes such as `/usr/local//bin/node`) pass through as path strings.
    """
    if not raw:
        return None, "node"
    if raw.startswith("@") or raw.startswith("//") or raw.startswith(":") or (not raw.startswith("/") and "//" in raw):
        err = validate_repo_qualified_target("config[\"rolldown\"][\"node\"]", raw)
        if err:
            fail(err)
        return raw, ""
    return None, raw

_DEFAULT_NODE_DEP, _DEFAULT_NODE_PATH = parse_node_config(read_root_config("rolldown", "node", ""))

def _resolve_node(dep_attr, path_attr):
    """Returns the bound `RunInfo` executable target when set, otherwise a command or path string."""
    if dep_attr != None:
        return dep_attr[RunInfo]
    if path_attr:
        return path_attr
    fail("rolldown_toolchain: one of `node` or `node_path` must be set")

def _rolldown_toolchain_impl(ctx):
    default_tsconfig = ctx.attrs.default_tsconfig
    stock_runner = ctx.attrs.stock_runner
    return [
        DefaultInfo(),
        RolldownToolchainInfo(
            default_tsconfig = default_tsconfig[TsConfigInfo] if default_tsconfig else None,
            default_typecheck = ctx.attrs.default_typecheck,
            node = _resolve_node(ctx.attrs.node, ctx.attrs.node_path),
            runner = (ctx.attrs.runner or stock_runner)[RunInfo],
            stock_runner = stock_runner[RunInfo],
            typechecker = ctx.attrs.typechecker[RunInfo],
        ),
    ]

_rolldown_toolchain = rule(
    doc = "Declares the Rolldown runner, type checker, and Node.js runtime used by rules in a workspace.",
    impl = _rolldown_toolchain_impl,
    attrs = {
        "default_tsconfig": attrs.option(attrs.dep(providers = [TsConfigInfo]), default = None),
        "default_typecheck": attrs.bool(default = True),
        "node": attrs.option(attrs.exec_dep(providers = [RunInfo]), default = None),
        "node_path": attrs.string(default = ""),
        "runner": attrs.option(attrs.exec_dep(providers = [RunInfo]), default = None),
        "stock_runner": attrs.exec_dep(providers = [RunInfo], default = "@rules_rolldown//cli:rolldown-runner"),
        # Default to the embedded type checker so custom plugin toolchains inherit it automatically.
        # Weld builds exec deps lazily: the type checker only compiles when something is checked.
        "typechecker": attrs.exec_dep(
            providers = [RunInfo],
            default = "@rules_rolldown//typecheck:rolldown-typecheck",
        ),
    },
    is_toolchain = True,
)

def rolldown_toolchain(name, plugins = [], runner = None, node = None, node_path = None, **kwargs):
    """Declares the programs and defaults that the rules of a workspace use.

    Targets without custom plugins use the stock runner, so they stay cached when a plugin changes.

    Args:
      name: Target name.
      plugins: `rolldown_plugin` targets to link into a runner called `<name>_runner`.
      runner: `rolldown_runner` to use instead of `plugins`.
      node: Runnable Node.js target; `config["rolldown"]["node"]` when neither this nor `node_path` is set.
      node_path: Node.js command or path.
      **kwargs: `default_tsconfig` and `default_typecheck` (true unless set) for libraries and tests
        that do not set `tsconfig` or `typecheck` themselves, `stock_runner` (a runner with only the
        built-in plugins), `typechecker`, and common attributes.
    """
    if plugins and runner:
        fail("rolldown_toolchain: specify at most one of `plugins` and `runner`")
    if plugins:
        rolldown_runner(name = name + "_runner", plugins = plugins)
        runner = ":%s_runner" % name
    if node != None and node_path != None:
        fail("rolldown_toolchain: specify at most one of `node` and `node_path`")
    if node != None:
        resolved_node, resolved_node_path = node, ""
    elif node_path != None:
        resolved_node, resolved_node_path = None, node_path
    else:
        resolved_node, resolved_node_path = _DEFAULT_NODE_DEP, _DEFAULT_NODE_PATH
    _rolldown_toolchain(
        name = name,
        runner = runner,
        node = resolved_node,
        node_path = resolved_node_path,
        **kwargs
    )

def rolldown_toolchain_dep():
    """Toolchain dependency resolved from `config["rolldown"]["toolchain"]`, defaulting to the stock toolchain."""
    configured = read_root_config("rolldown", "toolchain", "")
    if configured:
        err = validate_repo_qualified_target("config[\"rolldown\"][\"toolchain\"]", configured)
        if err:
            fail(err)
    return attrs.toolchain_dep(
        default = configured or "@rules_rolldown//rules:rolldown",
        providers = [RolldownToolchainInfo],
    )

def node_action_env(ctx):
    """Returns minimal `PATH` env when the toolchain's Node.js is configured as a string command."""
    node = ctx.attrs._toolchain[RolldownToolchainInfo].node
    return {"PATH": DEFAULT_PATH} if type(node) == "string" else {}
