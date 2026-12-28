"""Builds custom Rolldown runner binaries in pure Buck2."""

load("//starlark:core.bzl", "render_cli_main")

# Crates linked into every custom runner; explicit cell names work both here and in downstream repos.
_BASE_DEPS = [
    "rules_rolldown//crates:banner_plugin",
    "rules_rolldown//crates:html_plugin",
    "rules_rolldown//crates:runner_lib",
    "third_party//rust:anyhow",
    "third_party//rust:serde",
    "third_party//rust:serde_json",
]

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

def rolldown_cli(name, plugins = {}, deps = [], visibility = []):
    """Builds a runner binary with extra Rust plugins compiled in using Buck2's Rust rules.

    Args:
      name: Name of the resulting `rust_binary` target.
      plugins: Mapping of Rust module name to `.rs` source file defining `pub fn register`.
      deps: Additional Buck2 `rust_library` dependencies needed by the custom plugins.
      visibility: Visibility list for the generated binary target.
    """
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
        visibility = visibility,
        deps = all_deps,
    )
