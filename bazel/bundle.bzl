# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Bazel `rolldown_manifest`, `rolldown_bundle` (no `srcs`), and `rolldown_dev` rules."""

load("//bazel:library.bzl", "collect_graph")
load(
    "//bazel:plugin.bzl",
    "DEFAULT_CLI_LABEL",
    "build_tool_manifest",
    "check_cli_has_plugins",
    "merge_plugin_tools",
    "parse_plugin_entries",
    "validate_target_plugins",
)
load(
    "//bazel:providers.bzl",
    "RolldownBundleInfo",
    "RolldownCliInfo",
    "RolldownGroupInfo",
    "RolldownLibraryInfo",
    "RolldownManifestInfo",
    "RolldownPageInfo",
    "RolldownPluginInfo",
    "RolldownSourceInfo",
    "format_label",
)
load("//bazel:test.bzl", "rolldown_test")
load(
    "//starlark:exports.bzl",
    "file_rel_path",
    "has_forbidden_asset_code_ext",
    "is_code_export_path",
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

def _resolve_target_entry_short_path(bundle_label, entry_name, target, root_direct_sources):
    if RolldownSourceInfo in target:
        src_info = target[RolldownSourceInfo]
        if src_info.is_ambient_dts:
            fail("%s: `entries[%r]` target %s is an ambient `.d.ts` target" % (bundle_label, entry_name, target.label))
        if "." in src_info.exports and is_code_export_path(src_info.exports["."]):
            return src_info.exports["."]
        if src_info.exports:
            code_exports = sorted(depset([sp for sp in src_info.exports.values() if is_code_export_path(sp)]).to_list())
            if len(code_exports) == 1:
                return code_exports[0]
            fail("%s: `entries[%r]` target %s has `exports` without a code `\".\"` entry" % (bundle_label, entry_name, target.label))
        if len(src_info.direct_sources) == 1:
            return src_info.direct_sources[0].short_path
        fail("%s: `entries[%r]` target %s has %d direct code files — declare `exports = {\".\": \"<entry>\"}`" % (bundle_label, entry_name, target.label, len(src_info.direct_sources)))
    files = target.files.to_list()
    if len(files) == 1 and is_code_export_path(files[0].short_path):
        sp = files[0].short_path
        if sp in root_direct_sources:
            return sp
        fail("%s: `entries[%r]` file %r is not owned by any root library in `deps`" % (bundle_label, entry_name, sp))
    fail("%s: `entries[%r]` target %s must provide `RolldownSourceInfo`" % (bundle_label, entry_name, target.label))

def _build_files_map(code_entries, extra_files, use_short_path = False):
    by_short = {f["short_path"]: f for f in code_entries}
    for f in extra_files:
        if f.short_path not in by_short:
            by_short[f.short_path] = {
                "short_path": f.short_path,
                "exec_path": f.short_path if use_short_path else f.path,
            }
    return [by_short[k] for k in sorted(by_short.keys())]

def _rolldown_manifest_impl(ctx):
    pkg = ctx.label.package
    pkg_prefix = pkg + "/" if pkg else ""
    prefix = ("@" + ctx.label.repo_name) if ctx.label.repo_name else ""
    bundle_label = "%s//%s:%s" % (prefix, pkg, ctx.attr.bundle_name)

    validated_user = validate_target_plugins(
        bundle_label,
        ctx.attr.rolldown_plugins,
        ctx.attr.plugin_options_json,
        ("bundle", "both"),
    )

    dedup_assets = depset(ctx.files.assets).to_list()
    for f in dedup_assets:
        if has_forbidden_asset_code_ext(f.short_path):
            fail("%s: code file %r is not allowed in `assets`; move code files to a `rolldown_lib`" % (bundle_label, f.short_path))
    dedup_data = depset(ctx.files.data).to_list()
    static_files = depset(dedup_assets + dedup_data).to_list()

    all_root_deps = []
    seen_roots = {}
    for d in ctx.attr.deps:
        if RolldownSourceInfo not in d:
            fail("%s: `deps` entry %s must provide `RolldownSourceInfo` (`rolldown_lib` / `rolldown_npm_lib`)" % (bundle_label, d.label))
        if d.label not in seen_roots:
            seen_roots[d.label] = True
            all_root_deps.append(d)

    for target in ctx.attr.entry_targets:
        if RolldownSourceInfo in target and target.label not in seen_roots:
            seen_roots[target.label] = True
            all_root_deps.append(target)

    root_direct_sources = {}
    for d in all_root_deps:
        for f in d[RolldownSourceInfo].direct_sources:
            root_direct_sources[f.short_path] = True

    resolved_entries = {}
    for ename, idx in zip(ctx.attr.entry_names, ctx.attr.entry_target_indices):
        resolved_entries[ename] = _resolve_target_entry_short_path(bundle_label, ename, ctx.attr.entry_targets[idx], root_direct_sources)

    plugin_runtime_deps = []
    seen_rt = {}
    for p in validated_user:
        for rt in p.info.runtime_deps:
            if RolldownSourceInfo not in rt:
                fail("%s: plugin %s `runtime_deps` entry %s must provide `RolldownSourceInfo`" % (bundle_label, p.info.label, rt.label))
            if rt.label not in seen_rt:
                seen_rt[rt.label] = True
                plugin_runtime_deps.append(rt)

    if ctx.attr.platform != "node":
        for d in all_root_deps + plugin_runtime_deps:
            if d[RolldownSourceInfo].platform == "node":
                fail("%s: Node-only dependency %s is not allowed on a browser `rolldown_bundle`" % (bundle_label, d.label))

    associate_labels = [format_label(a.label) for a in ctx.attr.associates]
    graph = collect_graph(
        bundle_label,
        all_root_deps,
        extra_runtime_deps = plugin_runtime_deps,
        associate_labels = associate_labels,
    )
    check_virtual_module_contracts(
        bundle_label,
        graph.required_contract_plugins,
        [p.info.plugin for p in validated_user],
    )

    entry_short_path = (
        resolve_entry_short_path(pkg, "", ctx.attr.entry, [f.short_path for f in graph.direct_dep_sources]) if ctx.attr.entry.strip() else ""
    )
    has_emits_entry = any([p.info.emits_entry for p in validated_user])
    if not entry_short_path and not resolved_entries and not has_emits_entry:
        fail("%s: specify `entry`, `entries`, or an entry-emitting plugin in `plugins`" % bundle_label)

    prod_scope_labels = {s["label"]: True for s in graph.prod_scopes}
    root_libs = []
    seen_root_labels = {}
    for d in all_root_deps:
        lbl = format_label(d.label)
        if (RolldownGroupInfo in d or RolldownLibraryInfo in d or lbl in prod_scope_labels) and lbl not in seen_root_labels:
            seen_root_labels[lbl] = True
            root_libs.append(lbl)

    prod_leaf_plugins = [p for p in validated_user if "prod" in p.info.modes]
    dev_leaf_plugins = [p for p in validated_user if "dev" in p.info.modes]
    prod_tools_by_name = merge_plugin_tools(bundle_label, [p.info.tools for p in prod_leaf_plugins] + graph.prod_scope_tools)
    dev_tools_by_name = merge_plugin_tools(bundle_label, [p.info.tools for p in dev_leaf_plugins] + graph.dev_scope_tools)
    prod_tool_manifest, prod_action_tools, _ = build_tool_manifest(ctx, bundle_label, prod_tools_by_name)
    dev_tool_manifest, _, dev_tool_runfiles = build_tool_manifest(ctx, bundle_label, dev_tools_by_name, use_short_path = True)

    static_map = {file_rel_path(f.short_path, pkg_prefix): f.short_path for f in static_files}
    bundle_assets = sorted(depset([f.short_path for f in dedup_assets]).to_list())
    bundle_assets_set = {p: True for p in bundle_assets}
    bundle_data_files = sorted(depset([f.short_path for f in dedup_data if f.short_path not in bundle_assets_set]).to_list())
    manifest_plugin_inputs = sorted(depset([f.short_path for f in ctx.files.plugin_inputs]).to_list())

    prod_files = _build_files_map(graph.files, graph.assets + static_files + ctx.files.plugin_inputs + graph.prod_scope_inputs)
    dev_files = _build_files_map(
        graph.dev_files,
        graph.assets + static_files + ctx.files.plugin_inputs + graph.dev_scope_inputs,
        use_short_path = True,
    )

    manifest_file = ctx.actions.declare_file(ctx.attr.bundle_name + "_manifest.json")
    ctx.actions.write(
        output = manifest_file,
        content = json.encode(build_bundle_manifest(
            label = bundle_label,
            workspace_name = "",
            package_name = pkg,
            entry = entry_short_path,
            entries = resolved_entries,
            platform = ctx.attr.platform,
            target = ctx.attr.target,
            define = ctx.attr.define,
            files = prod_files,
            dirs = [{"short_path": d.short_path, "exec_path": d.path} for d in sorted(graph.tree_dirs, key = lambda d: d.short_path)],
            static_files = static_map,
            root_libs = root_libs,
            bundle_assets = bundle_assets,
            bundle_data_files = bundle_data_files,
            plugin_inputs = manifest_plugin_inputs,
            plugin_tools = prod_tool_manifest,
            module_mappings = graph.module_mappings,
            dts_modules = graph.dts_modules,
            extensions = graph.extensions,
            bundle_plugins = [
                {"plugin": p.info.plugin, "options": p.options, "track_usage": p.info.track_usage}
                for p in prod_leaf_plugins
            ],
            scopes = graph.prod_scopes,
            direct_prebundled_deps = graph.direct_prebundled_deps,
        )),
    )

    dev_manifest_file = ctx.actions.declare_file(ctx.attr.bundle_name + "_dev_manifest.json")
    ctx.actions.write(
        output = dev_manifest_file,
        content = json.encode(build_bundle_manifest(
            label = bundle_label,
            workspace_name = "",
            package_name = pkg,
            entry = entry_short_path,
            entries = resolved_entries,
            platform = ctx.attr.platform,
            target = ctx.attr.target,
            define = ctx.attr.define,
            files = dev_files,
            dirs = [{"short_path": d.short_path, "exec_path": d.short_path} for d in sorted(graph.dev_tree_dirs, key = lambda d: d.short_path)],
            static_files = static_map,
            root_libs = root_libs,
            bundle_assets = bundle_assets,
            bundle_data_files = bundle_data_files,
            plugin_inputs = manifest_plugin_inputs,
            plugin_tools = dev_tool_manifest,
            module_mappings = graph.module_mappings,
            dts_modules = graph.dts_modules,
            extensions = graph.extensions,
            bundle_plugins = [
                {"plugin": p.info.plugin, "options": p.options, "track_usage": p.info.track_usage}
                for p in dev_leaf_plugins
            ],
            scopes = graph.dev_scopes,
            direct_prebundled_deps = graph.direct_prebundled_deps,
        )),
    )

    bundle_inputs = depset(
        [manifest_file] + static_files + ctx.files.plugin_inputs + ctx.files.plugin_data,
        transitive = [graph.all_inputs],
    )
    dev_inputs = depset(
        [dev_manifest_file] + static_files + ctx.files.plugin_inputs + ctx.files.plugin_data,
        transitive = [graph.dev_all_inputs],
    )
    prod_required = [(p.info.plugin, bundle_label) for p in prod_leaf_plugins] + graph.prod_scope_required_plugins
    dev_required = [(p.info.plugin, bundle_label) for p in dev_leaf_plugins] + graph.dev_scope_required_plugins
    return [
        DefaultInfo(files = depset([manifest_file]), runfiles = ctx.runfiles(files = [manifest_file])),
        RolldownManifestInfo(
            bundle_inputs = bundle_inputs,
            dev_inputs = dev_inputs,
            has_entry = bool(entry_short_path) or bool(resolved_entries),
            has_multiple_entries = bool(resolved_entries),
            has_dir_output_plugin = any([p.info.dir_output for p in validated_user]),
            manifest_file = manifest_file,
            dev_manifest_file = dev_manifest_file,
            static_files = static_files,
            plugin_tools = prod_action_tools,
            dev_tool_runfiles = dev_tool_runfiles,
            prod_required_plugins = prod_required,
            dev_required_plugins = dev_required,
            platform = ctx.attr.platform,
        ),
    ]

_rolldown_manifest_rule = rule(
    implementation = _rolldown_manifest_impl,
    attrs = {
        "bundle_name": attr.string(mandatory = True),
        "entry": attr.string(default = ""),
        "entry_names": attr.string_list(default = []),
        "entry_targets": attr.label_list(allow_files = True, default = []),
        "entry_target_indices": attr.int_list(default = []),
        "assets": attr.label_list(allow_files = True, default = []),
        "data": attr.label_list(allow_files = True, default = []),
        "rolldown_plugins": attr.label_list(providers = [RolldownPluginInfo], default = []),
        "plugin_options_json": attr.string_list(default = []),
        "plugin_inputs": attr.label_list(allow_files = True, default = []),
        "plugin_data": attr.label_list(allow_files = True, default = []),
        "deps": attr.label_list(default = []),
        "associates": attr.label_list(default = []),
        "platform": attr.string(default = "browser", values = ["browser", "node"]),
        "target": attr.string(default = "esnext"),
        "define": attr.string_dict(default = {}),
    },
)

def _rolldown_bundle_impl(ctx):
    info = ctx.attr.manifest[RolldownManifestInfo]
    check_cli_has_plugins(format_label(ctx.label), ctx.attr.cli, info.prod_required_plugins)
    is_dir = ctx.attr.dir_output or ctx.attr.chunks or info.has_multiple_entries or not info.has_entry or info.has_dir_output_plugin
    if is_dir:
        out = ctx.actions.declare_directory(ctx.label.name + "_rolldown_bundle")
        outputs = [out]
        map_out = None
    else:
        ext = ".mjs" if ctx.attr.format == "esm" else (".cjs" if ctx.attr.format == "cjs" else ".js")
        out = ctx.actions.declare_file(ctx.label.name + ext)
        map_out = ctx.actions.declare_file(out.basename + ".map") if ctx.attr.sourcemap else None
        outputs = [out] + ([map_out] if map_out else [])

    args = ctx.actions.args()
    args.add_all(bundle_cli_args(
        manifest_path = info.manifest_file.path,
        out_path = out.path,
        format = ctx.attr.format,
        build_mode = "dev" if ctx.attr.dev_mode else "bundle",
        minify = ctx.attr.minify,
        chunks = ctx.attr.chunks,
        dir_output = is_dir,
        copy_static_files = ctx.attr.copy_static_files,
        sourcemap = ctx.attr.sourcemap,
        dev_mode = ctx.attr.dev_mode,
    ))
    ctx.actions.run(
        executable = ctx.attr.cli[RolldownCliInfo].exe,
        arguments = [args],
        inputs = info.bundle_inputs,
        tools = info.plugin_tools,
        outputs = outputs,
        mnemonic = "RolldownBundle",
        progress_message = "Bundling %s" % ctx.label,
    )
    files = depset(outputs + info.static_files)
    providers = [
        DefaultInfo(files = files, runfiles = ctx.runfiles(transitive_files = files)),
    ]
    if is_dir:
        providers.append(RolldownPageInfo(entry = "index.html", site_dir = out, static_files = info.static_files))
    else:
        providers.append(RolldownBundleInfo(js = out, sourcemap = map_out))
    return providers

_rolldown_bundle_rule = rule(
    implementation = _rolldown_bundle_impl,
    attrs = {
        "manifest": attr.label(providers = [RolldownManifestInfo], mandatory = True),
        "cli": attr.label(
            default = Label(DEFAULT_CLI_LABEL),
            providers = [RolldownCliInfo],
            cfg = "exec",
        ),
        "minify": attr.bool(default = False),
        "chunks": attr.bool(default = False),
        "dir_output": attr.bool(default = False),
        "sourcemap": attr.bool(default = False),
        "dev_mode": attr.bool(default = False),
        "format": attr.string(default = "esm"),
        "copy_static_files": attr.bool(default = False),
    },
)

def _rolldown_dev_impl(ctx):
    info = ctx.attr.manifest[RolldownManifestInfo]
    check_cli_has_plugins(format_label(ctx.label), ctx.attr.cli, info.dev_required_plugins)
    cli_info = ctx.attr.cli[RolldownCliInfo]
    runner_exec = cli_info.exe.executable
    out_runner = ctx.actions.declare_file(ctx.label.name + ".sh")
    watch_flag = " --watch" if ctx.attr.watch else ""
    ctx.actions.write(
        output = out_runner,
        is_executable = True,
        content = """\
#!/bin/sh
set -eu
exec "./{runner}" dev --manifest "./{manifest}" --port {port}{watch} "$@"
""".format(
            runner = runner_exec.short_path,
            manifest = info.dev_manifest_file.short_path,
            port = ctx.attr.port,
            watch = watch_flag,
        ),
    )
    all_runfiles = depset(
        [out_runner, runner_exec] + info.static_files,
        transitive = [info.dev_inputs],
    )
    return [
        DefaultInfo(
            files = depset([out_runner, info.dev_manifest_file] + info.static_files),
            executable = out_runner,
            runfiles = ctx.runfiles(transitive_files = all_runfiles)
                .merge(cli_info.runfiles)
                .merge(info.dev_tool_runfiles),
        ),
    ]

rolldown_dev = rule(
    doc = "Runnable raw-source Rolldown dev server consuming raw sources for all libraries.",
    implementation = _rolldown_dev_impl,
    executable = True,
    attrs = {
        "manifest": attr.label(providers = [RolldownManifestInfo], mandatory = True),
        "cli": attr.label(
            default = Label(DEFAULT_CLI_LABEL),
            providers = [RolldownCliInfo],
            cfg = "exec",
        ),
        "port": attr.int(default = 4173),
        "watch": attr.bool(default = False),
    },
)

def rolldown_bundle(
        name,
        dep = None,
        deps = None,
        entry = "",
        entries = None,
        assets = None,
        data = None,
        plugins = None,
        plugin_data = None,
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
        tests = None,
        screenshot_tests = None,
        tags = None,
        visibility = None,
        **kwargs):
    """Bundles `rolldown_lib` deps (NO `srcs` allowed) with optional HTML/directory output, dev server, and tests."""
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
    clean_entry = entry.strip() if entry else ""
    entry_names = []
    entry_targets = []
    entry_target_indices = []
    if entries != None:
        lowered = lower_bundle_entries(name, entries)
        entry_names = lowered["entry_names"]
        entry_targets = lowered["entry_targets"]
        entry_target_indices = lowered["entry_target_indices"]

    user_parsed = parse_plugin_entries(plugins, "rolldown_bundle(%s)" % name)
    resolved_deps = ([dep] if dep else []) + list(deps or [])
    resolved_chunks = (entries != None) if chunks == None else chunks
    is_dir_output = bool(dir_output or resolved_chunks or entry_names or (not clean_entry) or user_parsed.dir_output)
    resolved_format = resolve_bundle_format(format = format, is_dir = is_dir_output, platform = platform)
    copy_static_files = is_dir_output and not user_parsed.inlines_static_files

    manifest_target = "_%s_manifest" % name
    _rolldown_manifest_rule(
        name = manifest_target,
        bundle_name = name,
        entry = clean_entry,
        entry_names = entry_names,
        entry_targets = entry_targets,
        entry_target_indices = entry_target_indices,
        assets = depset(assets or []).to_list(),
        data = depset(data or []).to_list(),
        rolldown_plugins = user_parsed.labels,
        plugin_options_json = user_parsed.options_json,
        plugin_inputs = user_parsed.inputs,
        plugin_data = depset(plugin_data or []).to_list(),
        deps = depset(resolved_deps).to_list(),
        platform = platform,
        target = target,
        define = define or {},
        tags = tags,
        visibility = ["//visibility:private"],
    )

    bundle_kwargs = dict(kwargs)
    if cli != None:
        bundle_kwargs["cli"] = cli
    _rolldown_bundle_rule(
        name = name,
        manifest = ":" + manifest_target,
        minify = minify,
        chunks = resolved_chunks,
        dir_output = is_dir_output,
        copy_static_files = copy_static_files,
        sourcemap = sourcemap,
        dev_mode = dev_mode,
        format = resolved_format,
        tags = tags,
        visibility = visibility,
        **bundle_kwargs
    )

    if platform != "node":
        dev_kwargs = {}
        if cli != None:
            dev_kwargs["cli"] = cli
        rolldown_dev(
            name = name + "_dev",
            manifest = ":" + manifest_target,
            port = port,
            watch = False,
            tags = tags,
            visibility = visibility,
            **dev_kwargs
        )
        rolldown_dev(
            name = name + "_dev_watch",
            manifest = ":" + manifest_target,
            port = port,
            watch = True,
            tags = tags,
            visibility = visibility,
            **dev_kwargs
        )

    if tests:
        rolldown_test(
            name = "%s_test" % name,
            target = ":" + name,
            srcs = tests,
            cli = cli,
            screenshot = False,
            tags = tags,
            visibility = visibility,
        )
    if screenshot_tests:
        rolldown_test(
            name = "%s_screenshot_test" % name,
            target = ":" + name,
            srcs = screenshot_tests,
            cli = cli,
            screenshot = True,
            tags = tags,
            visibility = visibility,
        )
