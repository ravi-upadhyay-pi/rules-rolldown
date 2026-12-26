"""Builds runners with Cargo."""

load("//starlark:core.bzl", "render_cli_main")

DEFAULT_CLI = "//buck2:cli"

def cli_attr():
    return attrs.exec_dep(providers = [RunInfo], default = DEFAULT_CLI)

_MANIFEST = """[package]
name = "custom-runner"
version = "0.0.0"
edition = "2024"

[workspace]

[dependencies]
anyhow = "1.0"
banner_plugin = { path = "../crates/plugins/banner" }
html_plugin = { path = "../crates/plugins/html" }
rules_rolldown = { path = "../crates/runner" }
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
"""

_BUILD = """set -eu
cp -RL "$1" "$BUCK_SCRATCH_PATH/src"
cp "$BUCK_SCRATCH_PATH/src/crates/Cargo.lock" "$BUCK_SCRATCH_PATH/src/runner/Cargo.lock"
cargo build --release --manifest-path "$BUCK_SCRATCH_PATH/src/runner/Cargo.toml"
cp "$BUCK_SCRATCH_PATH/src/runner/target/release/custom-runner" "$2"
"""

def _rolldown_cli_impl(ctx):
    modules = "".join(["mod %s;\n" % name for name in ctx.attrs.plugins])
    files = {
        "runner/Cargo.toml": ctx.actions.write("Cargo.toml", _MANIFEST),
        "runner/src/main.rs": ctx.actions.write(
            "main.rs",
            modules + render_cli_main(ctx.attrs.plugins.keys()),
        ),
    }
    for name, source in ctx.attrs.plugins.items():
        files["runner/src/%s.rs" % name] = source
    for source in ctx.attrs._crates[DefaultInfo].default_outputs:
        files["crates/" + source.short_path] = source
    workspace = ctx.actions.symlinked_dir("workspace", files)
    out = ctx.actions.declare_output("rolldown-runner")
    ctx.actions.run(
        cmd_args("sh", "-c", _BUILD, "sh", workspace, out.as_output()),
        category = "cargo_build",
        local_only = True,
    )
    return [DefaultInfo(default_output = out), RunInfo(args = cmd_args(out))]

rolldown_cli = rule(
    doc = "A runner with extra plugins; `plugins` maps module name to a Rust file with `register`.",
    impl = _rolldown_cli_impl,
    attrs = {
        "plugins": attrs.dict(attrs.string(), attrs.source(), default = {}),
        "_crates": attrs.dep(default = "//crates:sources"),
    },
)

def _sources_impl(ctx):
    return [DefaultInfo(default_outputs = ctx.attrs.srcs)]

sources = rule(impl = _sources_impl, attrs = {"srcs": attrs.list(attrs.source())})
