"""Builds a runner containing custom Rust plugins."""

load("@bazel_skylib//rules:write_file.bzl", "write_file")
load("@rules_rust//rust:defs.bzl", "rust_binary")
load("//starlark:core.bzl", "render_cli_main")

CLI = attr.label(
    doc = "Runner to use; build one with `rolldown_cli` to add plugins.",
    default = Label("//bazel:cli"),
    executable = True,
    cfg = "exec",
)

def rolldown_cli(name, plugins, **kwargs):
    """Links plugin crates into one runner.

    Args:
      name: Target name, for the `cli` attribute of other rules.
      plugins: `rust_library` labels. Each crate exposes `pub fn register(&mut Registry)`.
      **kwargs: Passed to the `rust_binary`.
    """
    write_file(
        name = name + "_main",
        out = name + "_main.rs",
        content = [render_cli_main([native.package_relative_label(p).name for p in plugins])],
    )
    rust_binary(
        name = name,
        srcs = [name + "_main.rs"],
        edition = "2024",
        deps = plugins + [
            Label("//crates/plugins/banner:banner_plugin"),
            Label("//crates/plugins/html:html_plugin"),
            Label("//crates/runner:rules_rolldown"),
        ],
        **kwargs
    )
