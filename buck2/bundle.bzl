# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Buck2 `rolldown_bundle` (no `srcs`) and `rolldown_dev` rules backed by `//starlark`."""

load("//buck2:library.bzl", "collect_buck2_graph")
load(
    "//buck2:plugin.bzl",
    "DEFAULT_CLI_LABEL",
    "check_cli_has_plugins",
    "parse_plugin_entries",
    "validate_target_plugins",
)
load(
    "//buck2:providers.bzl",
    "RolldownBundleInfo",
    "RolldownCliInfo",
    "RolldownManifestInfo",
    "RolldownPageInfo",
    "RolldownPluginInfo",
    "RolldownSourceInfo",
)
load("//buck2:test.bzl", "rolldown_test")
load(
    "//starlark:exports.bzl",
    "file_rel_path",
    "resolve_entry_short_path",
)
load(
    "//starlark:manifest.bzl",
    "build_bundle_manifest",
    "bundle_cli_args",
)
load(
    "//starlark:validation.bzl",
    "check_virtual_module_contracts",
    "lower_bundle_entries",
    "resolve_bundle_format",
    "validate_rolldown_bundle_args",
)

def _rolldown_bundle_impl(ctx):
    pkg = ctx.label.package
    pkg_prefix = pkg + "/" if pkg else ""
    bundle_label = ("//" + pkg + ":" + ctx.label.name) if pkg else ("//:" + ctx.label.name)

    validated_user = validate_target_plugins(
        bundle_label,
        ctx.attrs.rolldown_plugins,
        ctx.attrs.plugin_options_json,
        ("bundle", "both"),
    )
    graph = collect_buck2_graph(bundle_label, ctx.attrs.deps)
    check_virtual_module_contracts(
        bundle_label,
        graph["required_contract_plugins"],
        [p["info"].plugin for p in validated_user],
    )

    prod_plugins = [p for p in validated_user if "prod" in p["info"].modes]
    dev_plugins = [p for p in validated_user if "dev" in p["info"].modes]
    prod_required = [(p["info"].plugin, bundle_label) for p in prod_plugins] + graph["prod_required_plugins"]
    check_cli_has_plugins(bundle_label, ctx.attrs.cli, prod_required)

    direct_src_paths = []
    for d in ctx.attrs.deps:
        for f in d[RolldownSourceInfo].direct_sources:
            direct_src_paths.append(f.short_path)
    entry_short = resolve_entry_short_path(pkg, "", ctx.attrs.entry, direct_src_paths) if ctx.attrs.entry else ""

    static_files = list(ctx.attrs.assets) + list(ctx.attrs.data)
    static_map = {file_rel_path(f.short_path, pkg_prefix): f.short_path for f in static_files}
    root_libs = [str(d.label) for d in ctx.attrs.deps]

    prod_files = [{"short_path": f.short_path, "exec_path": f.short_path} for f in graph["raw_sources"] + graph["assets"] + static_files]
    dev_raw = list(graph["raw_sources"])
    for lib in graph["prebundled_libs"]:
        dev_raw.extend(lib["raw_srcs"])
    dev_files = [{"short_path": f.short_path, "exec_path": f.short_path} for f in dev_raw + graph["assets"] + static_files]

    manifest_file = ctx.actions.write_json(
        "{}_manifest.json".format(ctx.label.name),
        build_bundle_manifest(
            label = bundle_label,
            workspace_name = "",
            package_name = pkg,
            entry = entry_short,
            entries = {},
            platform = ctx.attrs.platform,
            target = ctx.attrs.target,
            define = dict(ctx.attrs.define),
            files = prod_files,
            dirs = [{"short_path": d.short_path, "exec_path": d.short_path} for d in graph["tree_dirs"]],
            static_files = static_map,
            root_libs = root_libs,
            bundle_assets = [f.short_path for f in ctx.attrs.assets],
            bundle_data_files = [f.short_path for f in ctx.attrs.data],
            plugin_inputs = [],
            plugin_tools = {},
            module_mappings = graph["module_mappings"],
            dts_modules = graph["dts_modules"],
            extensions = {},
            bundle_plugins = [
                {"plugin": p["info"].plugin, "options": p["options"], "track_usage": p["info"].track_usage}
                for p in prod_plugins
            ],
            scopes = graph["prod_scopes"],
            direct_prebundled_deps = graph["direct_prebundled_deps"],
        ),
    )
    dev_manifest_file = ctx.actions.write_json(
        "{}_dev_manifest.json".format(ctx.label.name),
        build_bundle_manifest(
            label = bundle_label,
            workspace_name = "",
            package_name = pkg,
            entry = entry_short,
            entries = {},
            platform = ctx.attrs.platform,
            target = ctx.attrs.target,
            define = dict(ctx.attrs.define),
            files = dev_files,
            dirs = [],
            static_files = static_map,
            root_libs = root_libs,
            bundle_assets = [f.short_path for f in ctx.attrs.assets],
            bundle_data_files = [f.short_path for f in ctx.attrs.data],
            plugin_inputs = [],
            plugin_tools = {},
            module_mappings = graph["module_mappings"],
            dts_modules = graph["dts_modules"],
            extensions = {},
            bundle_plugins = [
                {"plugin": p["info"].plugin, "options": p["options"], "track_usage": p["info"].track_usage}
                for p in dev_plugins
            ],
            scopes = graph["dev_scopes"],
            direct_prebundled_deps = graph["direct_prebundled_deps"],
        ),
    )

    has_dir_plugin = any([p["info"].dir_output for p in validated_user])
    is_dir = ctx.attrs.dir_output or ctx.attrs.chunks or has_dir_plugin or (not entry_short)
    if is_dir:
        out = ctx.actions.declare_output("{}_rolldown_bundle".format(ctx.label.name), dir = True)
    else:
        ext = ".mjs" if ctx.attrs.format == "esm" else (".cjs" if ctx.attrs.format == "cjs" else ".js")
        out = ctx.actions.declare_output("{}{}".format(ctx.label.name, ext))

    cli_flags = bundle_cli_args(
        manifest_path = "",
        out_path = "",
        format = ctx.attrs.format,
        build_mode = "dev" if ctx.attrs.dev_mode else "bundle",
        minify = ctx.attrs.minify,
        chunks = ctx.attrs.chunks,
        dir_output = is_dir,
        copy_static_files = is_dir,
        sourcemap = ctx.attrs.sourcemap,
        dev_mode = ctx.attrs.dev_mode,
    )
    cmd = cmd_args([
        ctx.attrs.cli[RolldownCliInfo].exe,
        "bundle",
        "--manifest",
        manifest_file,
        "--out",
        out.as_output(),
        "--format",
        ctx.attrs.format,
        "--build-mode",
        "dev" if ctx.attrs.dev_mode else "bundle",
    ])
    for flag in ("--minify", "--chunks", "--dir-output", "--copy-static-files", "--sourcemap", "--dev-mode"):
        if flag in cli_flags:
            cmd.add(flag)
    hidden = list(graph["raw_sources"]) + list(graph["assets"]) + list(graph["tree_dirs"]) + static_files
    cmd.add(cmd_args(hidden = hidden))
    ctx.actions.run(cmd, category = "rolldown_bundle")

    providers = [
        DefaultInfo(default_output = out, other_outputs = [manifest_file, dev_manifest_file]),
        RolldownManifestInfo(
            bundle_inputs = hidden,
            dev_inputs = dev_raw + list(graph["assets"]) + static_files,
            has_entry = bool(entry_short),
            has_multiple_entries = False,
            has_dir_output_plugin = has_dir_plugin,
            manifest_file = manifest_file,
            dev_manifest_file = dev_manifest_file,
            static_files = static_files,
            prod_required_plugins = prod_required,
            dev_required_plugins = [(p["info"].plugin, bundle_label) for p in dev_plugins] + graph["dev_required_plugins"],
            platform = ctx.attrs.platform,
        ),
    ]
    if is_dir:
        providers.append(RolldownPageInfo(entry = "index.html", site_dir = out, static_files = static_files))
    else:
        providers.append(RolldownBundleInfo(js = out, sourcemap = None))
    return providers

# Intentionally has NO `srcs` attribute: rolldown_bundle only accepts rolldown_lib deps.
_rolldown_bundle_rule = rule(
    impl = _rolldown_bundle_impl,
    attrs = {
        "entry": attrs.string(default = ""),
        "deps": attrs.list(attrs.dep(providers = [RolldownSourceInfo]), default = []),
        "assets": attrs.list(attrs.source(), default = []),
        "data": attrs.list(attrs.source(), default = []),
        "rolldown_plugins": attrs.list(attrs.dep(providers = [RolldownPluginInfo]), default = []),
        "plugin_options_json": attrs.list(attrs.string(), default = []),
        "cli": attrs.dep(default = DEFAULT_CLI_LABEL, providers = [RolldownCliInfo]),
        "minify": attrs.bool(default = False),
        "chunks": attrs.bool(default = False),
        "dir_output": attrs.bool(default = False),
        "sourcemap": attrs.bool(default = False),
        "dev_mode": attrs.bool(default = False),
        "format": attrs.string(default = "esm"),
        "platform": attrs.string(default = "browser"),
        "target": attrs.string(default = "esnext"),
        "define": attrs.dict(key = attrs.string(), value = attrs.string(), default = {}),
    },
)

def _rolldown_dev_impl(ctx):
    info = ctx.attrs.target[RolldownManifestInfo]
    runner = ctx.attrs.cli[RolldownCliInfo].exe
    cmd = cmd_args([
        runner,
        "dev",
        "--manifest",
        info.dev_manifest_file,
        "--port",
        str(ctx.attrs.port),
    ])
    if ctx.attrs.watch:
        cmd.add("--watch")
    cmd.add(cmd_args(hidden = info.dev_inputs))
    return [
        DefaultInfo(default_output = info.dev_manifest_file),
        RunInfo(args = cmd),
    ]

rolldown_dev = rule(
    impl = _rolldown_dev_impl,
    attrs = {
        "target": attrs.dep(providers = [RolldownManifestInfo]),
        "cli": attrs.dep(default = DEFAULT_CLI_LABEL, providers = [RolldownCliInfo]),
        "port": attrs.int(default = 4173),
        "watch": attrs.bool(default = False),
    },
)

def rolldown_bundle(
        name,
        dep = None,
        deps = [],
        entry = "",
        entries = None,
        assets = [],
        data = [],
        plugins = [],
        cli = None,
        minify = False,
        chunks = None,
        dir_output = False,
        sourcemap = False,
        dev_mode = False,
        format = "",
        platform = "browser",
        target = "esnext",
        define = None,
        port = 4173,
        tests = [],
        screenshot_tests = [],
        visibility = ["PUBLIC"],
        **kwargs):
    """Bundles `rolldown_lib` deps (NO `srcs` allowed) and generates `_dev`/`_test` targets."""
    validate_rolldown_bundle_args(
        name = name,
        dep = dep,
        deps = deps,
        entry = entry,
        entries = entries,
        assets = assets,
        plugins = plugins,
        format = format,
        platform = platform,
        port = port,
        extra_kwargs = kwargs,
    )
    if entries != None:
        lower_bundle_entries(name, entries)
    parsed = parse_plugin_entries(plugins, "rolldown_bundle(%s)" % name)
    resolved_deps = ([dep] if dep else []) + list(deps or [])
    resolved_chunks = (entries != None) if chunks == None else chunks
    is_dir = bool(dir_output or resolved_chunks or parsed["dir_output"] or not entry)
    resolved_format = resolve_bundle_format(format = format, is_dir = is_dir, platform = platform)
    extra = {}
    if cli != None:
        extra["cli"] = cli
    _rolldown_bundle_rule(
        name = name,
        entry = entry,
        deps = resolved_deps,
        assets = assets,
        data = data,
        rolldown_plugins = parsed["labels"],
        plugin_options_json = parsed["options_json"],
        minify = minify,
        chunks = resolved_chunks,
        dir_output = is_dir,
        sourcemap = sourcemap,
        dev_mode = dev_mode,
        format = resolved_format,
        platform = platform,
        target = target,
        define = define or {},
        visibility = visibility,
        **extra
    )
    if platform != "node":
        rolldown_dev(
            name = "%s_dev" % name,
            target = ":%s" % name,
            port = port,
            watch = False,
            visibility = visibility,
            **extra
        )
        rolldown_dev(
            name = "%s_dev_watch" % name,
            target = ":%s" % name,
            port = port,
            watch = True,
            visibility = visibility,
            **extra
        )
    if tests:
        rolldown_test(
            name = "%s_test" % name,
            target = ":%s" % name,
            srcs = tests,
            cli = cli,
            screenshot = False,
            watch = False,
            visibility = visibility,
        )
        rolldown_test(
            name = "%s_test_watch" % name,
            target = ":%s" % name,
            srcs = tests,
            cli = cli,
            screenshot = False,
            watch = True,
            visibility = visibility,
        )
    if screenshot_tests:
        rolldown_test(
            name = "%s_screenshot_test" % name,
            target = ":%s" % name,
            srcs = screenshot_tests,
            cli = cli,
            screenshot = True,
            watch = False,
            visibility = visibility,
        )
        rolldown_test(
            name = "%s_screenshot_test_watch" % name,
            target = ":%s" % name,
            srcs = screenshot_tests,
            cli = cli,
            screenshot = True,
            watch = True,
            visibility = visibility,
        )
