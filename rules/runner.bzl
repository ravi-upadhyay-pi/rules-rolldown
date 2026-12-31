"""The Weld `rolldown_runner` rule, which links plugins into a runner."""

load("@third_party//rust_rules:defs.bzl", "rust_binary")
load("//starlark:core.bzl", "render_runner_main")
load("//rules:providers.bzl", "RolldownPluginInfo", "label_id")
load("//rules:rust_deps.bzl", "rust_deps")

# Explicit repo names work both here and in downstream repositories.
_PLUGIN_SDK = "@rules_rolldown//:plugin_sdk"
_PLUGIN_DEPS = [_PLUGIN_SDK] + rust_deps("anyhow", "serde", "serde_json")
_RUNNER_DEPS = [
    "@rules_rolldown//plugins/banner:banner",
    "@rules_rolldown//plugins/html:html",
    "@rules_rolldown//runner:runner",
]
_RESERVED_CRATES = ("main", "banner_plugin", "html_plugin", "rolldown_plugin_api", "rules_rolldown", "std")
_RUST_KEYWORDS = (
    "abstract",
    "as",
    "async",
    "await",
    "become",
    "box",
    "break",
    "const",
    "continue",
    "crate",
    "do",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "final",
    "fn",
    "for",
    "gen",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "macro",
    "match",
    "mod",
    "move",
    "mut",
    "override",
    "priv",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "unsafe",
    "unsized",
    "use",
    "virtual",
    "where",
    "while",
    "yield",
)

def _is_rust_ident(name):
    if not name or name == "_" or name in _RUST_KEYWORDS:
        return False
    first = name[0]
    if not ((first >= "a" and first <= "z") or (first >= "A" and first <= "Z") or first == "_"):
        return False
    for i in range(1, len(name)):
        ch = name[i]
        is_ok = (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch == "_"
        if not is_ok:
            return False
    return True

def crates_error(crates):
    """Returns why a runner cannot register the plugin crates, given as `(crate name, label)`, or `None`."""
    owners = {}
    for crate, label in crates:
        if not _is_rust_ident(crate):
            return "crate name %r of %s is not a valid ASCII Rust identifier" % (crate, label)
        if crate in _RESERVED_CRATES:
            return "crate name %r of %s is reserved" % (crate, label)
        if owners.setdefault(crate, label) != label:
            return "%s and %s are both named %r; set `crate` on one of them" % (owners[crate], label, crate)
    return None

def runner_deps(deps, repo, package):
    """The crates of the stock runner and `deps`, as in `unique_deps`."""
    return unique_deps(_RUNNER_DEPS, deps, repo, package)

def plugin_deps(deps, repo, package):
    """The plugin SDK with the crates in its interface and `deps`, as in `unique_deps`."""
    return unique_deps(_PLUGIN_DEPS, deps, repo, package)

def unique_deps(base, deps, repo, package):
    """`base` and `deps` without repeats, as `rustc` rejects a crate that is named twice.

    Args:
      base: Repo-qualified labels.
      deps: Labels of additional crates, returned as written.
      repo: Name of the repo that uses them.
      package: Path of the package that uses them.
    """
    result = list(base)
    seen = {_canonical_label(label, repo, package): True for label in base}
    for dep in deps:
        key = _canonical_label(dep, repo, package)
        if key not in seen:
            seen[key] = True
            result.append(dep)
    return result

def _canonical_label(label, repo, package):
    """One spelling for all labels of a target. Only for comparing, as `repo` may be unknown to itself."""
    if label.startswith(":"):
        label = "//" + package + label
    label = repo + label if label.startswith("//") else label.removeprefix("@")
    if ":" not in label:
        label += ":" + label.rsplit("/", 1)[-1]
    # The SDK is an alias of this target.
    return _PLUGIN_SDK.removeprefix("@") if label == "rules_rolldown//plugin_api:plugin_api" else label

def runner_plugins_error(plugins):
    """Returns why `plugins` cannot be linked into a `rolldown_runner`, or `None`."""
    for plugin in plugins:
        if plugin.builtin:
            return "built-in plugin `%s` is already in every runner; remove it from `plugins`" % plugin.plugin_name
        if not plugin.rust_lib:
            return "plugin `%s` has no Rust library to link" % plugin.plugin_name
    return None

def _runner_main_impl(ctx):
    plugins = [plugin[RolldownPluginInfo] for plugin in ctx.attrs.plugins]
    error = runner_plugins_error(plugins)
    if error:
        fail("%s: %s" % (label_id(ctx.label), error))
    # Plugins may share a crate.
    crates = [(plugin.crate_name, label_id(plugin.rust_lib)) for plugin in plugins]
    error = crates_error(crates)
    if error:
        fail("%s: %s" % (label_id(ctx.label), error))
    return [DefaultInfo(default_output = ctx.actions.write("main.rs", render_runner_main(dict(crates).keys())))]

_runner_main = rule(
    doc = "Generates the `main.rs` that registers the built-in and custom plugins.",
    impl = _runner_main_impl,
    attrs = {
        "plugins": attrs.list(attrs.dep(providers = [RolldownPluginInfo]), default = []),
    },
)

def rolldown_runner(name, plugins = [], deps = [], visibility = ["PUBLIC"], **kwargs):
    """Builds a runner that contains `plugins` and the built-in ones.

    Args:
      name: Target name.
      plugins: `rolldown_plugin` targets, from any package or repository.
      deps: Rust libraries to link besides the plugins.
      visibility: Targets that may use the runner.
      **kwargs: Remaining attributes of `rust_binary`.
    """
    main = "_%s_main" % name
    _runner_main(name = main, plugins = plugins)
    rust_binary(
        name = name,
        crate_root = "main.rs",
        edition = "2024",
        mapped_srcs = {"main.rs": ":" + main},
        visibility = visibility,
        # A plugin target provides what its Rust library does, so it links like one.
        deps = runner_deps(plugins + deps, repo_name(), package_name()),
        **kwargs
    )
