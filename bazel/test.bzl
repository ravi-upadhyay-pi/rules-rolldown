"""The Bazel `rolldown_test` rule."""

load("@bazel_skylib//rules:common_settings.bzl", "BuildSettingInfo")
load("//bazel:bundle.bzl", "FORCE_RAW", "link_inputs", "run_bundle", "static_file_map")
load("//bazel:cli.bzl", "CLI")
load(
    "//bazel:library.bzl",
    "BUNDLE_PLUGIN_ATTRS",
    "PLUGIN_ATTRS",
    "bound_plugins",
    "link_info",
    "plugin_kwargs",
)
load("//bazel:providers.bzl", "RolldownInfo", "label_id")
load("//starlark:core.bzl", "PLATFORMS", "bundle_spec", "library_spec", "logical_path", "test_platform")

def _rolldown_test_impl(ctx):
    id = label_id(ctx.label)
    platform = test_platform(id, ctx.attr.env, ctx.attr.screenshot)
    deps = {dep.label: dep for dep in ctx.attr.deps + ctx.attr.associates}.values()
    srcs = {logical_path(file.short_path): file.path for file in ctx.files.srcs}
    library = library_spec(
        id = id,
        name = "",
        srcs = srcs,
        exports = {},
        deps = [dep[RolldownInfo] for dep in deps],
        define = {},
        tsconfig = json.decode(ctx.attr.tsconfig),
        module_types = {},
        side_effects = None,
        platforms = PLATFORMS,
        plugins = bound_plugins(ctx),
        bundle_imports = [],
        keep_deps = [],
    )
    raw = ctx.attr.force_raw or ctx.attr._force_raw[BuildSettingInfo].value
    # Include source-plugin input files with the test library so linking can read them when
    # transforming `srcs`; bundle-plugin inputs are passed separately below.
    library_files = ctx.files.srcs + ctx.files.plugin_inputs
    link = link_inputs(link_info(deps, library, library_files, {}), ctx.attr.mode, raw)
    entries = {
        "test%d" % index: struct(library = id, path = path)
        for index, path in enumerate([path for path in srcs if ".test." in path])
    }
    static_files = static_file_map(ctx)
    spec = bundle_spec(
        label = id,
        entries = entries,
        libraries = link.libraries,
        platform = platform,
        mode = ctx.attr.mode,
        plugins = bound_plugins(ctx, prefix = "bundle_"),
        sourcemap = True,
        static_files = {path: file.path for path, file in static_files.items()},
        associates = [associate[RolldownInfo].id for associate in ctx.attr.associates],
        allow_node_builtins = ctx.attr.env != "browser",
    )
    own_files = static_files.values() + ctx.files.bundle_plugin_inputs
    bundle = run_bundle(ctx, spec, depset(own_files, transitive = [link.files]))
    node = ctx.toolchains["@rules_nodejs//nodejs:toolchain_type"].nodeinfo.node
    command = [
        ctx.executable.cli.short_path,
        "test",
        "--env",
        ctx.attr.env,
        "--node",
        node.short_path,
        "--bundle",
        bundle.short_path,
    ]
    runfiles = [ctx.executable.cli, node, bundle]
    if ctx.attr.env == "happy-dom":
        command += ["--dom", ctx.file._dom.short_path + "/happy_dom.mjs"]
        runfiles.append(ctx.file._dom)
    if ctx.attr.screenshot:
        command.append("--screenshot")
    launcher = ctx.actions.declare_file(ctx.label.name)
    script = "#!/bin/sh\nexec %s\n" % " ".join(command + entries.keys())
    ctx.actions.write(launcher, script, is_executable = True)
    return [
        DefaultInfo(executable = launcher, runfiles = ctx.runfiles(files = runfiles)),
        RunEnvironmentInfo(inherited_environment = ["PATH", "ROLLDOWN_BROWSER"]),
    ]

_rolldown_test = rule(
    implementation = _rolldown_test_impl,
    attrs = PLUGIN_ATTRS | BUNDLE_PLUGIN_ATTRS | {
        "srcs": attr.label_list(allow_files = True, mandatory = True),
        "deps": attr.label_list(providers = [RolldownInfo]),
        "associates": attr.label_list(providers = [RolldownInfo]),
        "env": attr.string(default = "happy-dom"),
        "screenshot": attr.bool(),
        "static_files": attr.string_keyed_label_dict(allow_files = True),
        "mode": attr.string(default = "development"),
        "tsconfig": attr.string(default = "{}"),
        "force_raw": attr.bool(),
        "cli": CLI,
        "_dom": attr.label(default = Label("//bazel/happy_dom"), allow_single_file = True, cfg = "exec"),
        "_force_raw": FORCE_RAW,
    },
    toolchains = ["@rules_nodejs//nodejs:toolchain_type"],
    test = True,
)

def rolldown_test(name, srcs, plugins = [], bundle_plugins = [], tsconfig = {}, **kwargs):
    """Runs each `*.test.*` file in `srcs`; other files are helpers. A test fails by throwing.

    Args:
      name: Target name.
      srcs: Test files and their helpers.
      plugins: `plugin(...)` uses that change the files in `srcs`, as in `rolldown_lib`.
      bundle_plugins: `plugin(...)` uses that the tested libraries rely on, as in
        `rolldown_bundle`.
      tsconfig: Same as in `rolldown_lib`.
      **kwargs: `deps`, `associates` (libraries whose private files the test may import), `env`
        (`happy-dom` for a simulated DOM, `node`, or `browser` for a real one), `screenshot` (save
        a PNG; needs `env = "browser"`), `static_files` (path to file, served from `/` in a browser
        and placed next to the test in Node), `mode`, `force_raw`, `cli`, and common attributes.
    """
    _rolldown_test(
        name = name,
        srcs = srcs,
        tsconfig = json.encode(tsconfig),
        **(plugin_kwargs(plugins) | plugin_kwargs(bundle_plugins, prefix = "bundle_") | kwargs)
    )
