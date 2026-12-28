"""Builds custom Rolldown runner binaries in pure Buck2."""

load("//starlark:core.bzl", "render_cli_main")

# Crates linked into every custom runner; explicit cell names work both here and in downstream repos.
_BASE_DEPS = [
    "rules_rolldown//crates:banner_plugin",
    "rules_rolldown//crates:html_plugin",
    "rules_rolldown//crates:runner_lib",
    "third_party//rust/anyhow/1.0.105:anyhow",
    "third_party//rust/serde/1.0.230:serde",
    "third_party//rust/serde_json/1.0.157:serde_json",
]
_RESERVED_PLUGIN_NAMES = ("main", "banner_plugin", "html_plugin", "rules_rolldown", "std")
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

def validate_plugins(plugins):
    """Returns an error string if any plugin name is invalid/reserved or any source path repeats."""
    seen_sources = {}
    for plugin_name, source in plugins.items():
        if not _is_rust_ident(plugin_name):
            return "rolldown_cli: plugin name {} is not a valid ASCII Rust identifier".format(repr(plugin_name))
        if plugin_name in _RESERVED_PLUGIN_NAMES:
            return "rolldown_cli: plugin name {} is reserved".format(repr(plugin_name))
        if source in seen_sources:
            return "rolldown_cli: duplicate plugin source {} for {} and {}".format(
                repr(source),
                repr(seen_sources[source]),
                repr(plugin_name),
            )
        seen_sources[source] = plugin_name
    return None

def _render_cli_main_impl(ctx):
    # Emit `mod <name>;` above `main()` so `rustc` loads each mapped plugin file from `src/`.
    modules = "".join(["mod %s;\n" % name for name in ctx.attrs.plugins])
    out = ctx.actions.write("main.rs", modules + render_cli_main(ctx.attrs.plugins))
    return [DefaultInfo(default_output = out)]

_render_cli_main = rule(
    doc = "Generates the `main.rs` entrypoint registering stock and custom plugins.",
    impl = _render_cli_main_impl,
    attrs = {
        "plugins": attrs.list(attrs.string(), default = []),
    },
)

def rolldown_cli(name, plugins = {}, deps = [], **kwargs):
    """Builds a runner binary with extra Rust plugins compiled in using Buck2's Rust rules.

    Args:
      name: Name of the resulting `rust_binary` target.
      plugins: Mapping of Rust module name to `.rs` source file defining `pub fn register`.
      deps: Additional Buck2 `rust_library` dependencies needed by the custom plugins.
      **kwargs: Additional attributes forwarded to `rust_binary` (for example `visibility`).
    """
    err = validate_plugins(plugins)
    if err:
        fail(err)
    main_target = "_%s_main" % name
    _render_cli_main(
        name = main_target,
        plugins = sorted(plugins.keys()),
    )
    # Map generated `main.rs` and plugin files into a flat `src/` layout so `mod <plugin>;`
    # resolves regardless of where plugin sources live in the repository.
    mapped_srcs = {":" + main_target: "src/main.rs"}
    for plugin_name, source in plugins.items():
        mapped_srcs[source] = "src/%s.rs" % plugin_name
    all_deps = list(_BASE_DEPS)
    for dep in deps:
        if dep not in all_deps:
            all_deps.append(dep)
    native.rust_binary(
        name = name,
        crate_root = "src/main.rs",
        edition = "2024",
        mapped_srcs = mapped_srcs,
        deps = all_deps,
        **kwargs
    )
