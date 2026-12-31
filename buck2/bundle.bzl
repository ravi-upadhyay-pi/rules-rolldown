"""The Buck2 `rolldown_bundle`, `rolldown_dev`, and `rolldown_test` rules."""

load(
    "//buck2:library.bzl",
    "BUNDLE_PLUGIN_ATTRS",
    "PLUGIN_ATTRS",
    "TYPECHECK_ATTRS",
    "bound_plugins",
    "library_info",
    "plugin_kwargs",
    "tsconfig_options",
    "typecheck_validations",
)
load("//buck2:providers.bzl", "LibrarySet", "RolldownInfo", "label_id", "owned_path", "unique_artifact_map")
load("//buck2:toolchain.bzl", "RolldownToolchainInfo", "rolldown_toolchain_dep")
load("//starlark:core.bzl", "bundle_spec", "emit_options", "library_spec", "test_platform")

def _libraries(ctx, infos, mode, raw):
    """Specs of every library in a link, using compiled ones unless `raw`."""
    roots = ctx.actions.tset(LibrarySet, children = [info.libraries for info in infos])
    libraries = []
    for library in roots.traverse(ordering = "postorder"):
        compiled = {} if raw or not library.compiled else {"compiled": library.compiled[mode]}
        # A compiled library's sources only matter by name, so they are not inputs.
        srcs = {"srcs": {path: "" for path in library.spec["srcs"]}} if compiled else {}
        libraries.append(library.spec | compiled | srcs)
    return libraries

def _run_bundle(ctx, spec, allow_cache_upload = None):
    out = ctx.actions.declare_output("dist", dir = True, has_content_based_path = True)
    extra = {} if allow_cache_upload == None else {"allow_cache_upload": allow_cache_upload}
    ctx.actions.run(
        cmd_args(
            ctx.attrs._toolchain[RolldownToolchainInfo].runner,
            "bundle",
            "--spec",
            ctx.actions.write_json("bundle.json", spec, with_inputs = True),
            "--out",
            out.as_output(),
        ),
        category = "rolldown_bundle",
        **extra
    )
    return out

def _spec(ctx, raw):
    infos = {name: dep[RolldownInfo] for name, dep in ctx.attrs.entries.items()}
    return bundle_spec(
        label = label_id(ctx.label),
        entries = {name: struct(library = info.id, path = None) for name, info in infos.items()},
        libraries = _libraries(ctx, infos.values(), ctx.attrs.mode, raw),
        platform = ctx.attrs.platform,
        mode = ctx.attrs.mode,
        format = ctx.attrs.format,
        target = ctx.attrs.target,
        define = ctx.attrs.define,
        plugins = bound_plugins(ctx),
        minify = ctx.attrs.minify,
        sourcemap = ctx.attrs.sourcemap,
        single_file = ctx.attrs.single_file,
        strict_execution_order = ctx.attrs.strict_execution_order,
        static_files = ctx.attrs.static_files,
    )

def _rolldown_bundle_impl(ctx):
    return [DefaultInfo(default_output = _run_bundle(ctx, _spec(ctx, ctx.attrs.force_raw)))]

def _rolldown_dev_impl(ctx):
    # A path without a content hash, so that a rebuild replaces the file the server is watching.
    dev_json = ctx.actions.declare_output("dev.json", has_content_based_path = False)
    spec_file = ctx.actions.write_json(
        dev_json.as_output(),
        _spec(ctx, raw = True),
        with_inputs = True,
    )
    port = str(ctx.attrs.port)
    return [
        # Building the target updates a server that is already running.
        DefaultInfo(default_outputs = [dev_json], other_outputs = [spec_file]),
        RunInfo(args = cmd_args(ctx.attrs._toolchain[RolldownToolchainInfo].runner, "dev", "--spec", spec_file, "--port", port)),
    ]

_ATTRS = PLUGIN_ATTRS | {
    "entries": attrs.dict(attrs.string(), attrs.dep(providers = [RolldownInfo])),
    "platform": attrs.string(default = "browser"),
    "format": attrs.string(default = "esm"),
    "target": attrs.string(default = ""),
    "define": attrs.dict(attrs.string(), attrs.string(), default = {}),
    "minify": attrs.bool(default = False),
    "sourcemap": attrs.bool(default = False),
    "single_file": attrs.bool(default = False),
    "strict_execution_order": attrs.bool(default = False),
    "static_files": attrs.dict(attrs.string(), attrs.source(allow_directory = True), default = {}),
    "_toolchain": rolldown_toolchain_dep(),
}

_rolldown_bundle = rule(
    impl = _rolldown_bundle_impl,
    attrs = _ATTRS | {
        "mode": attrs.string(default = "production"),
        "force_raw": attrs.bool(default = False),
    },
)

_rolldown_dev = rule(
    impl = _rolldown_dev_impl,
    attrs = _ATTRS | {
        "mode": attrs.string(default = "development"),
        "port": attrs.int(default = 4173),
    },
)

def _force_raw():
    """`-c rolldown.force_raw=true` links every library from sources."""
    return read_config("rolldown", "force_raw", "false") == "true"

def _entries(name, entry, entries):
    if (entry == None) == (not entries):
        fail("%s: set exactly one of `entry` and `entries`" % name)
    return entries or {name: entry}

def rolldown_bundle(name, entry = None, entries = {}, plugins = [], force_raw = False, **kwargs):
    """Links libraries into a directory.

    Args:
      name: Target name, and the output name of `entry`.
      entry: `rolldown_lib` whose `.` export starts the bundle.
      entries: Output name to `rolldown_lib`, for several entries.
      plugins: `plugin(...)` uses that shape the output.
      force_raw: Whether to ignore precompiled libraries.
      **kwargs: `platform` (`browser`, `node`, or `neutral`), `mode` (`production` or
        `development`), `format` (`esm`, `cjs`, `iife`), `target` (such as `es2020`), `define`,
        `minify`, `sourcemap`, `single_file`, `strict_execution_order`, `static_files` (output path
        to file or directory), and common attributes.
    """
    _rolldown_bundle(
        name = name,
        entries = _entries(name, entry, entries),
        force_raw = force_raw or _force_raw(),
        **(plugin_kwargs(plugins) | kwargs)
    )

def rolldown_dev(name, entry = None, entries = {}, plugins = [], **kwargs):
    """Serves a bundle from sources and reloads the page when they change.

    Args:
      name: Target name, for `buck2 run` from the project root.
      entry: `rolldown_lib` whose `.` export starts the bundle.
      entries: Output name to `rolldown_lib`, for several entries.
      plugins: `plugin(...)` uses that shape the output.
      **kwargs: `port`, and the attributes of `rolldown_bundle` except `force_raw`.
    """
    _rolldown_dev(
        name = name,
        entries = _entries(name, entry, entries),
        **(plugin_kwargs(plugins) | kwargs)
    )

def _rolldown_test_impl(ctx):
    id = label_id(ctx.label)
    platform = test_platform(id, ctx.attrs.env, ctx.attrs.screenshot)
    deps = {dep.label: dep for dep in ctx.attrs.deps + ctx.attrs.associates}.values()
    srcs, error = unique_artifact_map(
        id,
        "srcs",
        [(owned_path(ctx, source), source) for source in ctx.attrs.srcs],
    )
    if error:
        fail(error)
    tsconfig = tsconfig_options(ctx)
    library = library_spec(
        id = id,
        name = "",
        srcs = srcs,
        exports = {},
        deps = [dep[RolldownInfo] for dep in deps],
        types = [package[RolldownInfo] for package in ctx.attrs.types],
        define = {},
        tsconfig = emit_options(tsconfig),
        module_types = {},
        side_effects = None,
        platforms = [platform],
        # Apply `plugins` to the synthetic test library so transforms run on the test's own `srcs`.
        plugins = bound_plugins(ctx),
        bundle_imports = [],
        keep_deps = [],
    )
    entries = {
        "test%d" % index: struct(library = id, path = path)
        for index, path in enumerate([path for path in srcs if ".test." in path])
    }
    info = library_info(ctx, library, deps, types = ctx.attrs.types)
    associates = [associate[RolldownInfo].id for associate in ctx.attrs.associates]
    # Terminal test bundles have no downstream consumers, so skip uploading them to remote cache.
    bundle = _run_bundle(
        ctx,
        bundle_spec(
            label = id,
            entries = entries,
            libraries = _libraries(ctx, [info], ctx.attrs.mode, ctx.attrs.force_raw),
            platform = platform,
            mode = ctx.attrs.mode,
            # Attach `bundle_plugins` only to the final link for virtual modules and output shaping.
            plugins = bound_plugins(ctx, prefix = "bundle_"),
            sourcemap = True,
            static_files = ctx.attrs.static_files,
            associates = associates,
            allow_node_builtins = ctx.attrs.env != "browser",
        ),
        allow_cache_upload = False,
    )
    toolchain = ctx.attrs._toolchain[RolldownToolchainInfo]
    command = cmd_args(
        toolchain.runner,
        ["test", "--env", ctx.attrs.env, "--bundle"],
        bundle,
    )
    # Only attach `--node` for Node-backed test environments so browser tests and non-test
    # builds never download or materialize a hermetic Node.js binary.
    if ctx.attrs.env != "browser":
        command.add("--node", toolchain.node)
    if ctx.attrs.env == "happy-dom":
        dom = ctx.attrs._dom[DefaultInfo].default_outputs[0]
        command.add("--dom", cmd_args(dom, format = "{}/happy_dom.mjs"))
    if ctx.attrs.screenshot:
        command.add("--screenshot")
    command.add(entries.keys())
    validations = typecheck_validations(ctx, info, tsconfig, [platform], associates)
    return [
        DefaultInfo(default_output = bundle),
        RunInfo(args = command),
        ExternalRunnerTestInfo(type = "custom", command = [command]),
    ] + ([ValidationInfo(validations = validations)] if validations else [])

_rolldown_test = rule(
    impl = _rolldown_test_impl,
    attrs = PLUGIN_ATTRS | BUNDLE_PLUGIN_ATTRS | TYPECHECK_ATTRS | {
        "srcs": attrs.list(attrs.source()),
        "deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "associates": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "env": attrs.string(default = "happy-dom"),
        "screenshot": attrs.bool(default = False),
        "static_files": attrs.dict(attrs.string(), attrs.source(allow_directory = True), default = {}),
        "mode": attrs.string(default = "development"),
        "force_raw": attrs.bool(default = False),
        "_toolchain": rolldown_toolchain_dep(),
        "_dom": attrs.exec_dep(default = "//happy_dom:happy_dom"),
    },
)

def rolldown_test(
        name,
        srcs,
        plugins = [],
        bundle_plugins = [],
        force_raw = False,
        **kwargs):
    """Runs each `*.test.*` file in `srcs` after linking them into a test bundle.

    `plugins` transform the test's own `srcs` (like `rolldown_lib`); `bundle_plugins` attach to
    the test bundle link for virtual modules and output hooks (like `rolldown_bundle`).
    `tsconfig`, `typecheck`, and `types` work as in `rolldown_lib`.
    """
    _rolldown_test(
        name = name,
        srcs = srcs,
        force_raw = force_raw or _force_raw(),
        **(plugin_kwargs(plugins) | plugin_kwargs(bundle_plugins, prefix = "bundle_") | kwargs)
    )
