# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Sealed Buck2 `rolldown_lib` and `rolldown_npm_lib` rules backed by `//starlark`."""

load(
    "//buck2:plugin.bzl",
    "DEFAULT_CLI_LABEL",
    "check_cli_has_plugins",
    "parse_plugin_entries",
    "validate_target_plugins",
)
load(
    "//buck2:providers.bzl",
    "NpmSourceInfo",
    "RolldownCliInfo",
    "RolldownContractSet",
    "RolldownFileSet",
    "RolldownGroupInfo",
    "RolldownLibraryInfo",
    "RolldownPluginInfo",
    "RolldownPrebundledSet",
    "RolldownScopeSet",
    "RolldownSourceInfo",
    "RolldownStringSet",
)
load("//buck2:test.bzl", "rolldown_test")
load(
    "//starlark:exports.bzl",
    "build_export_entry_map",
    "has_forbidden_asset_code_ext",
    "has_forbidden_cts_ext",
    "is_code_export_path",
    "is_css_path",
    "lower_exports_dict",
    "validate_export_key",
)
load(
    "//starlark:graph.bzl",
    "build_direct_prebundled_deps",
    "check_scope_ownership",
    "collect_mode_scopes",
    "decode_kv_entries",
    "encode_kv_entries",
)
load(
    "//starlark:manifest.bzl",
    "build_depcheck_manifest",
    "build_prebundle_manifest",
    "prebundle_cli_args",
)
load(
    "//starlark:validation.bzl",
    "merge_tsconfigs",
    "resolve_module_name",
    "validate_module_types",
    "validate_rolldown_lib_args",
    "validate_tsconfig",
)

def _short_path(pkg, artifact):
    sp = artifact.short_path
    if pkg and not sp.startswith(pkg + "/"):
        return pkg + "/" + sp
    return sp

def collect_buck2_graph(owner_label, deps, associate_labels = ()):
    """Merges `RolldownSourceInfo` transitive sets for Buck2 bundles and dev servers."""
    associate_set = {lbl: True for lbl in associate_labels}
    raw_sources = []
    seen_src = {}
    assets = []
    seen_asset = {}
    tree_dirs = []
    lib_scopes = []
    prebundled_libs = []
    module_mapping_entries = []
    dts_modules = []
    required_contracts = []

    for d in deps:
        info = d[RolldownSourceInfo]
        for f in info.transitive_sources.traverse():
            if f.short_path not in seen_src:
                seen_src[f.short_path] = True
                raw_sources.append(f)
        for a in info.transitive_assets.traverse():
            if a.short_path not in seen_asset:
                seen_asset[a.short_path] = True
                assets.append(a)
        tree_dirs.extend(list(info.tree_dirs.traverse()))
        lib_scopes.extend(list(info.lib_scopes.traverse()))
        prebundled_libs.extend(list(info.prebundled_libs.traverse()))
        module_mapping_entries.extend(list(info.module_mappings.traverse()))
        dts_modules.extend(list(info.dts_modules.traverse()))
        required_contracts.extend(list(info.required_contract_plugins.traverse()))

    all_dev_scopes = list(lib_scopes) + [lib["scope_spec"] for lib in prebundled_libs]
    check_scope_ownership(owner_label, all_dev_scopes)

    prod_scope_entries = [{"scope": s, "is_prod_prebundled": False} for s in lib_scopes]
    dev_scope_entries = [{"scope": s, "is_prod_prebundled": False} for s in all_dev_scopes]
    for lib in prebundled_libs:
        is_assoc = lib["label"] in associate_set
        prod_scope_entries.append({"scope": lib["scope_spec"], "is_prod_prebundled": not is_assoc})

    prod_mode = collect_mode_scopes(prod_scope_entries, "prod", associate_labels)
    dev_mode = collect_mode_scopes(dev_scope_entries, "dev", associate_labels)

    direct_pb = []
    for d in deps:
        if RolldownLibraryInfo in d:
            lib = d[RolldownLibraryInfo]
            direct_pb.append({
                "label": str(d.label),
                "exports": lib.exports,
                "prebundle_dir_short_path": lib.prebundle_dir.short_path,
            })
    direct_prebundled_deps = build_direct_prebundled_deps(direct_pb, associate_labels)

    return {
        "raw_sources": raw_sources,
        "assets": assets,
        "tree_dirs": tree_dirs,
        "prebundled_libs": prebundled_libs,
        "prod_scopes": prod_mode["scopes"],
        "dev_scopes": dev_mode["scopes"],
        "prod_required_plugins": prod_mode["required_plugins"],
        "dev_required_plugins": dev_mode["required_plugins"],
        "direct_prebundled_deps": direct_prebundled_deps,
        "module_mappings": decode_kv_entries(module_mapping_entries),
        "dts_modules": dts_modules,
        "required_contract_plugins": required_contracts,
    }

def _rolldown_lib_impl(ctx):
    pkg = ctx.label.package
    target_label = ("//" + pkg + ":" + ctx.label.name) if pkg else ("//:" + ctx.label.name)
    validated_plugins = validate_target_plugins(
        target_label,
        ctx.attrs.rolldown_plugins,
        ctx.attrs.plugin_options_json,
        ("lib", "both"),
    )
    if ctx.attrs.prebundle:
        for p in validated_plugins:
            if p["info"].dir_output:
                fail("%s: plugin %r has `dir_output = True`, forbidden on `rolldown_lib(prebundle = True)`" % (target_label, p["info"].plugin))

    norm_module_types = validate_module_types(target_label, dict(ctx.attrs.module_types))
    target_tsconfig = validate_tsconfig(target_label, json.decode(ctx.attrs.tsconfig_json)) if ctx.attrs.tsconfig_json else {}
    effective_tsconfig = merge_tsconfigs(
        target_label,
        [{"label": p["info"].label, "tsconfig": p["info"].tsconfig} for p in validated_plugins],
        target_tsconfig,
    )

    srcs = list(ctx.attrs.srcs)
    assets = list(ctx.attrs.assets)
    for f in srcs:
        if has_forbidden_cts_ext(f.short_path):
            fail("%s: CommonJS TypeScript file %r is unsupported" % (target_label, f.short_path))
    for f in assets:
        if has_forbidden_asset_code_ext(f.short_path):
            fail("%s: code file %r is not allowed in `assets`" % (target_label, f.short_path))

    code_srcs = [f for f in srcs if is_code_export_path(f.short_path)]
    own_paths = {_short_path(pkg, f): True for f in srcs + assets}
    resolved_exports = {}
    for key, idx in zip(ctx.attrs.export_keys, ctx.attrs.export_target_indices):
        validate_export_key(target_label, key)
        sp = _short_path(pkg, ctx.attrs.export_targets[idx])
        if sp not in own_paths:
            fail("%s: `exports[%r]` file %r must belong to direct `srcs` or `assets`" % (target_label, key, sp))
        resolved_exports[key] = sp
    if ctx.attrs.module_name and not resolved_exports:
        fail("%s: `module_name` requires `exports` to be set" % target_label)

    source_deps = [d for d in ctx.attrs.deps if RolldownSourceInfo in d]
    contract_deps = [d for d in ctx.attrs.deps if RolldownPluginInfo in d]
    if ctx.attrs.platform != "node":
        for d in source_deps:
            if d[RolldownSourceInfo].platform == "node":
                fail("%s: Node-only dependency %s is not allowed on a browser `rolldown_lib`" % (target_label, d.label))

    sub_targets = {}
    if ctx.attrs.depcheck:
        dep_specs = []
        for d in source_deps:
            di = d[RolldownSourceInfo]
            dep_specs.append({
                "label": di.label,
                "owned_files": [_short_path("", f) for f in di.direct_owned_files],
                "owned_dirs": [_short_path("", f) for f in di.direct_owned_dirs],
                "module_mappings": di.direct_module_mappings,
                "bare_modules": di.direct_bare_modules,
                "module_name": di.module_name if di.module_name else None,
                "exports": di.exports,
                "virtual_modules": [],
                "virtual_module_prefixes": [],
                "is_ambient_dts": di.is_ambient_dts,
                "is_harness_or_runtime": False,
                "is_node_module": False,
            })
        depcheck_manifest = ctx.actions.write_json(
            "_{}_depcheck_manifest.json".format(ctx.label.name),
            build_depcheck_manifest(
                label = target_label,
                workspace_name = "",
                platform = ctx.attrs.platform,
                is_ambient_dts = False,
                tsconfig = effective_tsconfig,
                srcs = [{"short_path": _short_path(pkg, f), "exec_path": _short_path(pkg, f)} for f in srcs],
                assets = [{"short_path": _short_path(pkg, f), "exec_path": _short_path(pkg, f) if is_css_path(f.short_path) else ""} for f in assets],
                attached_virtual_modules = [],
                attached_virtual_module_prefixes = [],
                deps = dep_specs,
                keep_deps = list(ctx.attrs.keep_deps),
            ),
        )
        stamp = ctx.actions.declare_output("{}.depcheck.ok".format(ctx.label.name))
        depcheck_cmd = cmd_args([
            ctx.attrs._oxc_depcheck[DefaultInfo].default_outputs[0],
            "--manifest",
            depcheck_manifest,
            "--stamp",
            stamp.as_output(),
            cmd_args(hidden = srcs + [a for a in assets if is_css_path(a.short_path)]),
        ])
        ctx.actions.run(depcheck_cmd, category = "oxc_depcheck")
        sub_targets["depcheck"] = [DefaultInfo(default_output = stamp)]

    direct_dep_labels = [str(d.label) for d in source_deps]
    scope_dict = {
        "label": target_label,
        "owner_key": target_label,
        "package_name": pkg,
        "entry": resolved_exports.get(".", ""),
        "prebundled": ctx.attrs.prebundle,
        "module_name": ctx.attrs.module_name,
        "exports": resolved_exports,
        "prebundle_dirs": [],
        "prebundle_files": [],
        "srcs": [_short_path(pkg, f) for f in code_srcs],
        "assets": [_short_path(pkg, f) for f in assets],
        "direct_deps": sorted(direct_dep_labels),
        "plugins": [
            {
                "plugin": p["info"].plugin,
                "options": p["options"],
                "modes": list(p["info"].modes),
                "track_usage": p["info"].track_usage,
            }
            for p in validated_plugins
        ],
        "plugin_inputs": [],
        "module_types": norm_module_types,
        "define": dict(ctx.attrs.define),
        "jsx": effective_tsconfig.get("jsx", ""),
        "jsx_import_source": effective_tsconfig.get("jsxImportSource", ""),
        "jsx_factory": effective_tsconfig.get("jsxFactory", ""),
        "jsx_fragment_factory": effective_tsconfig.get("jsxFragmentFactory", ""),
    }

    trans_assets = ctx.actions.tset(
        RolldownFileSet,
        value = assets,
        children = [d[RolldownSourceInfo].transitive_assets for d in source_deps],
    )
    trans_mappings = ctx.actions.tset(
        RolldownStringSet,
        value = encode_kv_entries({}),
        children = [d[RolldownSourceInfo].module_mappings for d in source_deps],
    )
    trans_dts = ctx.actions.tset(
        RolldownStringSet,
        value = [],
        children = [d[RolldownSourceInfo].dts_modules for d in source_deps],
    )
    add_contracts = [
        {"plugin": c[RolldownPluginInfo].plugin, "label": c[RolldownPluginInfo].label, "owner": target_label}
        for c in contract_deps
    ]
    trans_contracts = ctx.actions.tset(
        RolldownContractSet,
        value = add_contracts,
        children = [d[RolldownSourceInfo].required_contract_plugins for d in source_deps],
    )

    # prebundle = False: ZERO bundle actions; transparent raw forwarding.
    if not ctx.attrs.prebundle:
        trans_sources = ctx.actions.tset(
            RolldownFileSet,
            value = code_srcs,
            children = [d[RolldownSourceInfo].transitive_sources for d in source_deps],
        )
        trans_dirs = ctx.actions.tset(
            RolldownFileSet,
            value = [],
            children = [d[RolldownSourceInfo].tree_dirs for d in source_deps],
        )
        trans_scopes = ctx.actions.tset(
            RolldownScopeSet,
            value = [scope_dict],
            children = [d[RolldownSourceInfo].lib_scopes for d in source_deps],
        )
        trans_prebundled = ctx.actions.tset(
            RolldownPrebundledSet,
            value = [],
            children = [d[RolldownSourceInfo].prebundled_libs for d in source_deps],
        )
        return [
            DefaultInfo(default_outputs = srcs + assets, sub_targets = sub_targets),
            RolldownGroupInfo(
                srcs = srcs,
                assets = assets,
                module_name = ctx.attrs.module_name,
                exports = resolved_exports,
                scope_spec = scope_dict,
            ),
            RolldownSourceInfo(
                label = target_label,
                direct_sources = code_srcs,
                direct_owned_files = srcs + assets,
                direct_owned_dirs = [],
                direct_module_mappings = {},
                direct_bare_modules = [],
                module_name = ctx.attrs.module_name,
                exports = resolved_exports,
                is_ambient_dts = False,
                platform = ctx.attrs.platform,
                transitive_sources = trans_sources,
                transitive_assets = trans_assets,
                tree_dirs = trans_dirs,
                lib_scopes = trans_scopes,
                prebundled_libs = trans_prebundled,
                module_mappings = trans_mappings,
                dts_modules = trans_dts,
                required_contract_plugins = trans_contracts,
            ),
        ]

    # prebundle = True: cached `<name>_prebundle/` directory excluding upstream deps from action inputs.
    export_entry_map = build_export_entry_map(target_label, resolved_exports, pkg)
    prod_plugins = [p for p in validated_plugins if "prod" in p["info"].modes]
    check_cli_has_plugins(target_label, ctx.attrs.cli, [(p["info"].plugin, target_label) for p in prod_plugins])

    lib_scope_for_prebundle = dict(scope_dict)
    lib_scope_for_prebundle["prebundled"] = False
    lib_scope_for_prebundle["direct_deps"] = None
    lib_scope_for_prebundle["plugins"] = [
        {"plugin": p["info"].plugin, "options": p["options"], "track_usage": p["info"].track_usage}
        for p in prod_plugins
    ]
    manifest_file = ctx.actions.write_json(
        "_{}_lib_manifest.json".format(ctx.label.name),
        build_prebundle_manifest(
            label = target_label,
            workspace_name = "",
            package_name = pkg,
            exports = resolved_exports,
            files = [{"short_path": _short_path(pkg, f), "exec_path": _short_path(pkg, f)} for f in srcs + assets],
            plugin_tools = {},
            scope = lib_scope_for_prebundle,
        ),
    )
    out_dir = ctx.actions.declare_output("{}_prebundle".format(ctx.label.name), dir = True)
    cli_args = prebundle_cli_args("", "", sourcemap = ctx.attrs.sourcemap)
    cmd = cmd_args([
        ctx.attrs.cli[RolldownCliInfo].exe,
        "bundle",
        "--manifest",
        manifest_file,
        "--out",
        out_dir.as_output(),
        "--format",
        "esm",
        "--external-deps",
        "--dir-output",
        "--chunks",
        "--build-mode",
        "lib",
    ])
    if "--sourcemap" in cli_args:
        cmd.add("--sourcemap")
    # Upstream `deps` intentionally omitted from hidden inputs for cache isolation!
    cmd.add(cmd_args(hidden = srcs + assets))
    ctx.actions.run(cmd, category = "oxc_library")

    scope_dict["prebundle_dirs"] = [out_dir.short_path]
    scope_dict["prebundle_files"] = sorted(export_entry_map.keys())
    lib_record = {
        "label": target_label,
        "prebundle_dir": out_dir,
        "export_entry_map": export_entry_map,
        "exports": resolved_exports,
        "module_name": ctx.attrs.module_name,
        "raw_srcs": code_srcs,
        "scope_spec": scope_dict,
    }
    trans_sources = ctx.actions.tset(
        RolldownFileSet,
        value = [],
        children = [d[RolldownSourceInfo].transitive_sources for d in source_deps],
    )
    trans_dirs = ctx.actions.tset(
        RolldownFileSet,
        value = [out_dir],
        children = [d[RolldownSourceInfo].tree_dirs for d in source_deps],
    )
    trans_scopes = ctx.actions.tset(
        RolldownScopeSet,
        value = [],
        children = [d[RolldownSourceInfo].lib_scopes for d in source_deps],
    )
    trans_prebundled = ctx.actions.tset(
        RolldownPrebundledSet,
        value = [lib_record],
        children = [d[RolldownSourceInfo].prebundled_libs for d in source_deps],
    )
    return [
        DefaultInfo(default_output = out_dir, sub_targets = sub_targets),
        RolldownLibraryInfo(
            prebundle_dir = out_dir,
            export_entry_map = export_entry_map,
            exports = resolved_exports,
            module_name = ctx.attrs.module_name,
            raw_srcs = code_srcs,
            assets = assets,
            scope_spec = scope_dict,
        ),
        RolldownSourceInfo(
            label = target_label,
            direct_sources = code_srcs,
            direct_owned_files = srcs + assets,
            direct_owned_dirs = [],
            direct_module_mappings = {},
            direct_bare_modules = [],
            module_name = ctx.attrs.module_name,
            exports = resolved_exports,
            is_ambient_dts = False,
            platform = ctx.attrs.platform,
            transitive_sources = trans_sources,
            transitive_assets = trans_assets,
            tree_dirs = trans_dirs,
            lib_scopes = trans_scopes,
            prebundled_libs = trans_prebundled,
            module_mappings = trans_mappings,
            dts_modules = trans_dts,
            required_contract_plugins = trans_contracts,
        ),
    ]

_rolldown_lib_rule = rule(
    impl = _rolldown_lib_impl,
    attrs = {
        "srcs": attrs.list(attrs.source(), default = []),
        "assets": attrs.list(attrs.source(), default = []),
        "deps": attrs.list(attrs.dep(), default = []),
        "keep_deps": attrs.list(attrs.string(), default = []),
        "export_keys": attrs.list(attrs.string(), default = []),
        "export_targets": attrs.list(attrs.source(), default = []),
        "export_target_indices": attrs.list(attrs.int(), default = []),
        "module_name": attrs.string(default = ""),
        "prebundle": attrs.bool(default = False),
        "cli": attrs.dep(default = DEFAULT_CLI_LABEL, providers = [RolldownCliInfo]),
        "sourcemap": attrs.bool(default = False),
        "rolldown_plugins": attrs.list(attrs.dep(providers = [RolldownPluginInfo]), default = []),
        "plugin_options_json": attrs.list(attrs.string(), default = []),
        "tsconfig_json": attrs.string(default = ""),
        "define": attrs.dict(key = attrs.string(), value = attrs.string(), default = {}),
        "module_types": attrs.dict(key = attrs.string(), value = attrs.string(), default = {}),
        "platform": attrs.string(default = "browser"),
        "depcheck": attrs.bool(default = True),
        "_oxc_depcheck": attrs.dep(default = "//crates/oxc_depcheck:oxc_depcheck_bin"),
    },
)

def rolldown_lib(
        name,
        srcs = [],
        assets = [],
        deps = [],
        keep_deps = [],
        exports = None,
        module_name = "",
        package_name = None,
        prebundle = False,
        cli = None,
        plugins = [],
        tsconfig = None,
        define = None,
        module_types = None,
        sourcemap = False,
        platform = "browser",
        depcheck = True,
        tests = [],
        screenshot_tests = [],
        visibility = ["PUBLIC"]):
    """Declares a Buck2 `rolldown_lib` sharing validation and manifest logic from `//starlark`."""
    owner = "rolldown_lib(%s)" % name
    validate_rolldown_lib_args(
        name = name,
        srcs = srcs,
        assets = assets,
        exports = exports,
        module_name = module_name,
        package_name = package_name,
        prebundle = prebundle,
        cli = cli,
        sourcemap = sourcemap,
        tsconfig = tsconfig,
        module_types = module_types,
        platform = platform,
    )
    resolved_mod = resolve_module_name(owner, module_name = module_name, package_name = package_name)
    parsed = parse_plugin_entries(plugins, owner)
    lowered = lower_exports_dict(owner, exports, srcs = srcs, prebundle = prebundle)
    extra = {}
    if cli != None:
        extra["cli"] = cli
    _rolldown_lib_rule(
        name = name,
        srcs = srcs,
        assets = assets,
        deps = deps,
        keep_deps = keep_deps,
        export_keys = lowered["keys"],
        export_targets = lowered["targets"],
        export_target_indices = lowered["target_indices"],
        module_name = resolved_mod,
        prebundle = prebundle,
        sourcemap = sourcemap,
        rolldown_plugins = parsed["labels"],
        plugin_options_json = parsed["options_json"],
        tsconfig_json = json.encode(tsconfig) if tsconfig else "",
        define = define or {},
        module_types = module_types or {},
        platform = platform,
        depcheck = depcheck,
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

def _npm_source_impl(ctx):
    runner = ctx.attrs._cli[RolldownCliInfo].exe
    out_js = ctx.actions.declare_output("{}.js".format(ctx.label.name))
    manifest = ctx.actions.declare_output("{}.npm.manifest.json".format(ctx.label.name))
    cmd = cmd_args([
        runner,
        "npm-fetch",
        "--package",
        ctx.attrs.package,
        "--version",
        ctx.attrs.version,
        "--registry",
        ctx.attrs.registry,
        "--out",
        out_js.as_output(),
        "--manifest",
        manifest.as_output(),
    ])
    if ctx.attrs.source_file != None:
        cmd.add("--source-file", ctx.attrs.source_file)
    ctx.actions.run(cmd, category = "rolldown_npm_fetch")
    return [
        DefaultInfo(default_output = out_js, other_outputs = [manifest]),
        NpmSourceInfo(
            package = ctx.attrs.package,
            version = ctx.attrs.version,
            source = out_js,
            manifest = manifest,
        ),
    ]

_npm_source_rule = rule(
    impl = _npm_source_impl,
    attrs = {
        "package": attrs.string(),
        "version": attrs.string(),
        "registry": attrs.string(default = "https://registry.npmjs.org"),
        "source_file": attrs.option(attrs.source(), default = None),
        "_cli": attrs.dep(default = DEFAULT_CLI_LABEL, providers = [RolldownCliInfo]),
    },
)

def rolldown_npm_lib(
        name,
        package,
        version,
        source_file = None,
        registry = "https://registry.npmjs.org",
        deps = [],
        plugins = [],
        cli = None,
        visibility = ["PUBLIC"]):
    """Materializes a pinned npm package source and wraps it in `rolldown_lib(prebundle = True)`."""
    src_target = "%s_npm_src" % name
    _npm_source_rule(
        name = src_target,
        package = package,
        version = version,
        registry = registry,
        source_file = source_file,
        visibility = visibility,
    )
    rolldown_lib(
        name = name,
        srcs = [":%s" % src_target],
        deps = deps,
        plugins = plugins,
        cli = cli,
        prebundle = True,
        module_name = package,
        exports = {".": ":%s" % src_target},
        depcheck = False,
        visibility = visibility,
    )
