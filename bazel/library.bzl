# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Sealed Bazel `rolldown_lib` and `rolldown_npm_lib` rules backed by `//starlark`."""

load("//bazel:check.bzl", "OXC_DEPCHECK_BIN", "register_oxc_depcheck_action", "validate_rolldown_deps")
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
    "NpmSourceInfo",
    "RolldownCliInfo",
    "RolldownGroupInfo",
    "RolldownLibraryInfo",
    "RolldownPluginInfo",
    "RolldownSourceInfo",
    "format_label",
)
load("//bazel:test.bzl", "rolldown_test")
load(
    "//starlark:exports.bzl",
    "ASSET_SKIP_BASENAMES",
    "CODE_EXTENSIONS",
    "CODE_ONLY_EXTENSIONS",
    "DATA_ASSET_EXTENSIONS",
    "build_export_entry_map",
    "dedupe_ts_over_js_records",
    "has_forbidden_asset_code_ext",
    "has_forbidden_cts_ext",
    "is_dts_path",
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

def filter_code_files(files, extra_exts = None):
    """Filters `files` to bundlable module sources."""
    allowed_exts = list(CODE_EXTENSIONS) + list(extra_exts or [])
    out = []
    seen = {}
    for f in files:
        if f.is_directory or f.extension not in allowed_exts:
            continue
        sp = f.short_path
        if sp in seen or is_dts_path(sp) or sp.endswith(".d.cts"):
            continue
        seen[sp] = True
        out.append(f)
    return out

def filter_asset_files(files, strict_extensions = True):
    """Filters `files` to non-code web assets."""
    out = []
    seen = {}
    for f in files:
        if f.is_directory:
            continue
        sp = f.short_path
        if sp in seen:
            continue
        if f.extension in CODE_ONLY_EXTENSIONS or is_dts_path(sp):
            continue
        if strict_extensions:
            if f.extension not in DATA_ASSET_EXTENSIONS or f.basename in ASSET_SKIP_BASENAMES:
                continue
        seen[sp] = True
        out.append(f)
    return out

def merge_source_infos(targets, direct_deps = None):
    """Collects transitive `depset` references from `RolldownSourceInfo` targets in O(1)."""
    trans_sources = []
    trans_assets = []
    trans_dirs = []
    trans_lib_scopes = []
    trans_prebundled_libs = []
    trans_base_inputs = []
    trans_module_mappings = []
    trans_dts = []
    trans_extensions = {}
    trans_required_contracts = []
    direct_dep_sources = []
    for d in targets:
        if RolldownSourceInfo not in d:
            continue
        info = d[RolldownSourceInfo]
        trans_sources.append(info.transitive_sources)
        trans_assets.append(info.transitive_assets)
        trans_dirs.append(info.tree_dirs)
        trans_lib_scopes.append(info.lib_scopes)
        trans_prebundled_libs.append(info.prebundled_libs)
        trans_base_inputs.append(info.base_inputs)
        trans_module_mappings.append(info.module_mappings)
        trans_dts.append(info.dts_modules)
        for ext_key, ext_ds in info.extensions.items():
            if ext_key not in trans_extensions:
                trans_extensions[ext_key] = []
            trans_extensions[ext_key].append(ext_ds)
        trans_required_contracts.append(info.required_contract_plugins)
        if direct_deps != None and d in direct_deps:
            direct_dep_sources.extend(info.direct_sources)
    return struct(
        trans_sources = trans_sources,
        trans_assets = trans_assets,
        trans_dirs = trans_dirs,
        trans_lib_scopes = trans_lib_scopes,
        trans_prebundled_libs = trans_prebundled_libs,
        trans_base_inputs = trans_base_inputs,
        trans_module_mappings = trans_module_mappings,
        trans_dts = trans_dts,
        trans_extensions = trans_extensions,
        trans_required_contracts = trans_required_contracts,
        direct_dep_sources = direct_dep_sources,
    )

def make_source_info(
        label,
        merged,
        direct_sources = [],
        direct_owned_files = None,
        direct_owned_dirs = None,
        direct_module_mappings = None,
        direct_bare_modules = (),
        module_name = "",
        exports = None,
        is_ambient_dts = False,
        platform = "browser",
        add_sources = [],
        add_assets = [],
        extra_trans_assets = [],
        add_dirs = [],
        add_lib_scopes = [],
        add_prebundled_libs = [],
        add_base_inputs = [],
        extra_trans_base_inputs = [],
        add_module_mappings = None,
        add_dts = [],
        add_required_contracts = []):
    """Constructs `RolldownSourceInfo` with O(1) transitive `depset` merges."""
    extensions = {}
    for k, ds_list in merged.trans_extensions.items():
        extensions[k] = depset(transitive = ds_list)
    return RolldownSourceInfo(
        label = label,
        direct_sources = direct_sources,
        direct_owned_files = direct_owned_files if direct_owned_files != None else depset(),
        direct_owned_dirs = direct_owned_dirs if direct_owned_dirs != None else depset(),
        direct_module_mappings = dict(direct_module_mappings or {}),
        direct_bare_modules = tuple(direct_bare_modules),
        module_name = module_name,
        exports = dict(exports or {}),
        is_ambient_dts = is_ambient_dts,
        platform = platform,
        transitive_sources = depset(add_sources, transitive = merged.trans_sources),
        transitive_assets = depset(add_assets, transitive = extra_trans_assets + merged.trans_assets),
        tree_dirs = depset(add_dirs, transitive = merged.trans_dirs),
        lib_scopes = depset(add_lib_scopes, transitive = merged.trans_lib_scopes),
        prebundled_libs = depset(add_prebundled_libs, transitive = merged.trans_prebundled_libs),
        base_inputs = depset(add_base_inputs, transitive = extra_trans_base_inputs + merged.trans_base_inputs),
        module_mappings = depset(encode_kv_entries(add_module_mappings or {}), transitive = merged.trans_module_mappings),
        dts_modules = depset(add_dts, transitive = merged.trans_dts),
        extensions = extensions,
        required_contract_plugins = depset(add_required_contracts, transitive = merged.trans_required_contracts),
    )

def _scope_struct_to_dict(s):
    return {
        "label": s.label,
        "owner_key": s.label,
        "package_name": s.package_name,
        "entry": s.entry,
        "prebundled": s.prebundled,
        "module_name": s.module_name,
        "exports": dict(s.exports),
        "prebundle_dirs": list(s.prebundle_dirs),
        "prebundle_files": list(s.prebundle_files),
        "srcs": list(s.srcs),
        "assets": list(s.assets),
        "direct_deps": list(s.direct_deps) if s.direct_deps != None else None,
        "plugins": [
            {
                "plugin": p.plugin,
                "options": json.decode(p.options_json),
                "modes": list(p.modes),
                "track_usage": p.track_usage,
            }
            for p in s.plugins
        ],
        "plugin_inputs": [f.short_path for f in s.plugin_inputs],
        "module_types": dict(s.module_types),
        "define": dict(s.define),
        "jsx": s.jsx,
        "jsx_import_source": s.jsx_import_source,
        "jsx_factory": s.jsx_factory,
        "jsx_fragment_factory": s.jsx_fragment_factory,
    }

def _dedupe_ts_over_js_files(files):
    records = [{"short_path": f.short_path, "extension": f.extension, "file": f} for f in files]
    return [r["file"] for r in dedupe_ts_over_js_records(records)]

def collect_graph(owner_label, deps, direct_srcs = (), extra_runtime_deps = (), associate_labels = ()):
    """Merges `RolldownSourceInfo` at leaf bundle/test boundaries for both prod and dev manifests."""
    associate_set = {lbl: True for lbl in associate_labels}
    all_targets = list(deps) + list(extra_runtime_deps)
    merged = merge_source_infos(all_targets, direct_deps = deps)
    base_code = _dedupe_ts_over_js_files(depset(list(direct_srcs), transitive = merged.trans_sources).to_list())
    lib_scopes = depset(transitive = merged.trans_lib_scopes).to_list()
    prebundled_libs = depset(transitive = merged.trans_prebundled_libs).to_list()

    all_dev_scopes = lib_scopes + [lib.scope_spec for lib in prebundled_libs]
    check_scope_ownership(owner_label, [_scope_struct_to_dict(s) for s in all_dev_scopes])

    prod_files = [{"short_path": f.short_path, "exec_path": f.path} for f in base_code]
    seen_prod_short = {f["short_path"]: True for f in prod_files}
    prod_prebundle_dirs = []
    prod_extra_raw_depsets = []
    prod_scope_structs = [struct(scope = s, is_prod_prebundled = False) for s in lib_scopes]
    dev_scope_structs = [struct(scope = s, is_prod_prebundled = False) for s in all_dev_scopes]

    for lib in prebundled_libs:
        if lib.label in associate_set:
            prod_extra_raw_depsets.append(lib.raw_srcs)
            prod_scope_structs.append(struct(scope = lib.scope_spec, is_prod_prebundled = False))
            continue
        prod_prebundle_dirs.append(lib.prebundle_dir)
        for src_short, rel_mjs in lib.export_entry_map:
            if src_short not in seen_prod_short:
                seen_prod_short[src_short] = True
                prod_files.append({
                    "short_path": src_short,
                    "exec_path": lib.prebundle_dir.path + "/" + rel_mjs,
                    "runfile_path": lib.prebundle_dir.short_path + "/" + rel_mjs,
                })
        prod_scope_structs.append(struct(scope = lib.scope_spec, is_prod_prebundled = True))

    if prod_extra_raw_depsets:
        extra_raw = _dedupe_ts_over_js_files(depset(transitive = prod_extra_raw_depsets).to_list())
        for f in extra_raw:
            if f.short_path not in seen_prod_short:
                seen_prod_short[f.short_path] = True
                prod_files.append({"short_path": f.short_path, "exec_path": f.path})

    prod_mode = collect_mode_scopes(
        [{"scope": _scope_struct_to_dict(e.scope), "is_prod_prebundled": e.is_prod_prebundled} for e in prod_scope_structs],
        "prod",
        associate_labels,
    )
    dev_mode = collect_mode_scopes(
        [{"scope": _scope_struct_to_dict(e.scope), "is_prod_prebundled": False} for e in dev_scope_structs],
        "dev",
        associate_labels,
    )

    prod_scope_inputs = []
    prod_scope_tools = []
    for idx in prod_mode["active_scope_indices"]:
        s = prod_scope_structs[idx].scope
        prod_scope_inputs.extend(s.plugin_inputs)
        if any(["prod" in p.modes for p in s.plugins]):
            prod_scope_tools.append(dict(s.tools))

    dev_scope_inputs = []
    dev_scope_tools = []
    for idx in dev_mode["active_scope_indices"]:
        s = dev_scope_structs[idx].scope
        dev_scope_inputs.extend(s.plugin_inputs)
        if any(["dev" in p.modes for p in s.plugins]):
            dev_scope_tools.append(dict(s.tools))

    all_inputs = depset(
        list(direct_srcs) + prod_prebundle_dirs + prod_scope_inputs,
        transitive = merged.trans_base_inputs + prod_extra_raw_depsets,
    )
    if prebundled_libs:
        dev_raw_depsets = [lib.raw_srcs for lib in prebundled_libs]
        dev_code = _dedupe_ts_over_js_files(
            depset(list(direct_srcs), transitive = merged.trans_sources + dev_raw_depsets).to_list(),
        )
        dev_files = [{"short_path": f.short_path, "exec_path": f.short_path} for f in dev_code]
        dev_all_inputs = depset(
            list(direct_srcs) + dev_scope_inputs,
            transitive = merged.trans_base_inputs + dev_raw_depsets,
        )
    else:
        dev_files = [{"short_path": f.short_path, "exec_path": f.short_path} for f in base_code]
        dev_all_inputs = depset(list(direct_srcs) + dev_scope_inputs, transitive = merged.trans_base_inputs)

    direct_pb_records = []
    for d in deps:
        if RolldownLibraryInfo in d:
            lib = d[RolldownLibraryInfo]
            direct_pb_records.append({
                "label": format_label(d.label),
                "exports": lib.exports,
                "prebundle_dir_short_path": lib.prebundle_dir.short_path,
            })
    direct_prebundled_deps = build_direct_prebundled_deps(direct_pb_records, associate_labels)

    extensions = {
        k: [json.decode(s) for s in depset(transitive = ds_list).to_list()]
        for k, ds_list in merged.trans_extensions.items()
    }
    base_tree_dirs = depset(transitive = merged.trans_dirs).to_list()
    prod_tree_dirs = depset(prod_prebundle_dirs, transitive = merged.trans_dirs).to_list()
    return struct(
        files = prod_files,
        dev_files = dev_files,
        assets = depset(transitive = merged.trans_assets).to_list(),
        tree_dirs = prod_tree_dirs,
        dev_tree_dirs = base_tree_dirs,
        direct_dep_sources = merged.direct_dep_sources,
        all_inputs = all_inputs,
        dev_all_inputs = dev_all_inputs,
        prod_scope_inputs = prod_scope_inputs,
        dev_scope_inputs = dev_scope_inputs,
        prod_scope_tools = prod_scope_tools,
        dev_scope_tools = dev_scope_tools,
        prod_scopes = prod_mode["scopes"],
        dev_scopes = dev_mode["scopes"],
        prod_scope_required_plugins = prod_mode["required_plugins"],
        dev_scope_required_plugins = dev_mode["required_plugins"],
        direct_prebundled_deps = direct_prebundled_deps,
        module_mappings = decode_kv_entries(depset(transitive = merged.trans_module_mappings).to_list()),
        dts_modules = depset(transitive = merged.trans_dts).to_list(),
        extensions = extensions,
        required_contract_plugins = [
            {"plugin": c.plugin, "label": c.label, "owner": c.owner}
            for c in depset(transitive = merged.trans_required_contracts).to_list()
        ],
    )

def _resolve_exports(owner_label, ctx, own_file_set):
    if len(ctx.attr.export_keys) != len(ctx.attr.export_target_indices):
        fail("%s: internal error: `export_keys` and `export_target_indices` length mismatch" % owner_label)
    resolved = {}
    for key, idx in zip(ctx.attr.export_keys, ctx.attr.export_target_indices):
        validate_export_key(owner_label, key)
        target = ctx.attr.export_targets[idx]
        files = target.files.to_list()
        if len(files) != 1:
            fail("%s: `exports[%r]` target %s must produce exactly 1 file, got %d" % (owner_label, key, target.label, len(files)))
        f = files[0]
        if f.short_path not in own_file_set:
            fail("%s: `exports[%r]` file %r must belong to direct `srcs` or `assets`" % (owner_label, key, f.short_path))
        resolved[key] = f.short_path
    return resolved

def _build_lib_scope(
        ctx,
        target_label,
        prebundled,
        code_srcs,
        lib_assets,
        validated_lib_plugins,
        effective_tsconfig,
        resolved_exports,
        direct_dep_labels,
        prebundle_dirs = (),
        prebundle_files = ()):
    tools = merge_plugin_tools(target_label, [p.info.tools for p in validated_lib_plugins])
    return struct(
        label = target_label,
        package_name = ctx.label.package,
        entry = resolved_exports.get(".", ""),
        prebundled = prebundled,
        module_name = ctx.attr.module_name,
        exports = tuple(sorted(resolved_exports.items())),
        prebundle_dirs = tuple(prebundle_dirs),
        prebundle_files = tuple(prebundle_files),
        srcs = tuple([f.short_path for f in code_srcs]),
        assets = tuple([f.short_path for f in lib_assets]),
        direct_deps = tuple(sorted(depset(direct_dep_labels).to_list())),
        plugins = tuple([
            struct(
                plugin = p.info.plugin,
                options_json = p.options_json,
                modes = p.info.modes,
                track_usage = p.info.track_usage,
            )
            for p in validated_lib_plugins
        ]),
        tools = tuple(sorted(tools.items())),
        plugin_inputs = tuple(ctx.files.plugin_inputs + ctx.files.plugin_data),
        module_types = tuple(sorted(ctx.attr.module_types.items())),
        define = tuple(sorted(ctx.attr.define.items())),
        jsx = effective_tsconfig.get("jsx", ""),
        jsx_import_source = effective_tsconfig.get("jsxImportSource", ""),
        jsx_factory = effective_tsconfig.get("jsxFactory", ""),
        jsx_fragment_factory = effective_tsconfig.get("jsxFragmentFactory", ""),
    )

def _rolldown_lib_impl(ctx):
    pkg = ctx.label.package
    target_label = format_label(ctx.label)
    validated_lib_plugins = validate_target_plugins(
        target_label,
        ctx.attr.rolldown_plugins,
        ctx.attr.plugin_options_json,
        ("lib", "both"),
    )
    if ctx.attr.prebundle:
        for p in validated_lib_plugins:
            if p.info.dir_output:
                fail(
                    "%s: plugin %r (%s) has `dir_output = True`, which is forbidden on `rolldown_lib(prebundle = True)`" %
                    (target_label, p.info.plugin, p.info.label),
                )

    norm_module_types = validate_module_types(target_label, dict(ctx.attr.module_types))
    target_tsconfig = validate_tsconfig(target_label, json.decode(ctx.attr.tsconfig_json)) if ctx.attr.tsconfig_json else {}
    effective_tsconfig = merge_tsconfigs(
        target_label,
        [{"label": p.info.label, "tsconfig": p.info.tsconfig} for p in validated_lib_plugins],
        target_tsconfig,
    )

    dedup_srcs = depset(ctx.files.srcs).to_list()
    for f in dedup_srcs:
        if has_forbidden_cts_ext(f.short_path):
            fail("%s: CommonJS TypeScript file %r (`.cts`/`.d.cts`) is unsupported" % (target_label, f.short_path))
    dedup_assets = depset(ctx.files.assets).to_list()
    for f in dedup_assets:
        if has_forbidden_asset_code_ext(f.short_path):
            fail("%s: code/typing file %r is not allowed in `assets`; move code files to `srcs`" % (target_label, f.short_path))

    extra_exts = [k.lstrip(".") for k in norm_module_types.keys()]
    code_srcs = filter_code_files(dedup_srcs, extra_exts)
    non_code_srcs = filter_asset_files(dedup_srcs, strict_extensions = False)
    lib_assets_list = depset(
        non_code_srcs + dedup_assets + filter_asset_files(ctx.files.data, strict_extensions = True),
    ).to_list()
    lib_assets = depset(lib_assets_list)

    own_file_set = {f.short_path: True for f in dedup_srcs + dedup_assets}
    resolved_exports = _resolve_exports(target_label, ctx, own_file_set)
    if ctx.attr.module_name and not resolved_exports:
        fail("%s: `module_name` requires `exports` to be set" % target_label)

    dep_info = validate_rolldown_deps(target_label, ctx.attr.deps, ctx.attr.keep_deps)
    for a in ctx.attr.associates:
        if RolldownSourceInfo not in a:
            fail("%s: `associates` entry %s must provide `RolldownSourceInfo`" % (target_label, a.label))
    plugin_runtime_deps = []
    seen_rt = {}
    for p in validated_lib_plugins:
        for rt in p.info.runtime_deps:
            if RolldownSourceInfo not in rt:
                fail("%s: plugin %s `runtime_deps` entry %s must provide `RolldownSourceInfo`" % (target_label, p.info.label, rt.label))
            if rt.label not in seen_rt:
                seen_rt[rt.label] = True
                plugin_runtime_deps.append(rt)

    all_source_deps = []
    seen_all_src = {}
    for d in dep_info.source_deps + list(ctx.attr.associates) + plugin_runtime_deps:
        if d.label not in seen_all_src:
            seen_all_src[d.label] = True
            all_source_deps.append(d)
    if ctx.attr.platform != "node":
        for d in all_source_deps:
            if d[RolldownSourceInfo].platform == "node":
                fail(
                    "%s: Node-only dependency %s (`platform = \"node\"`) is not allowed on a browser `rolldown_lib`" %
                    (target_label, d.label),
                )
    merged = merge_source_infos(all_source_deps)
    direct_dep_labels = [format_label(d.label) for d in all_source_deps]

    own_validations = []
    if ctx.attr.depcheck:
        depcheck_stamp = register_oxc_depcheck_action(
            ctx = ctx,
            target_label = target_label,
            direct_srcs = dedup_srcs,
            direct_assets = dedup_assets,
            attached_plugin_infos = [p.info for p in validated_lib_plugins],
            user_deps = ctx.attr.deps,
            keep_deps = ctx.attr.keep_deps,
            implicit_runtime_deps = plugin_runtime_deps,
            associates = ctx.attr.associates,
            effective_tsconfig = effective_tsconfig,
            is_ambient_dts = False,
            platform = ctx.attr.platform,
        )
        own_validations.append(depcheck_stamp)

    add_contracts = [
        struct(plugin = p[RolldownPluginInfo].plugin, label = p[RolldownPluginInfo].label, owner = target_label)
        for p in dep_info.contract_plugins
    ]
    direct_owned_files = depset(dedup_srcs + dedup_assets)

    # prebundle = False: ZERO bundle actions; transparent raw source forwarding.
    if not ctx.attr.prebundle:
        scope = _build_lib_scope(
            ctx = ctx,
            target_label = target_label,
            prebundled = False,
            code_srcs = code_srcs,
            lib_assets = lib_assets_list,
            validated_lib_plugins = validated_lib_plugins,
            effective_tsconfig = effective_tsconfig,
            resolved_exports = resolved_exports,
            direct_dep_labels = direct_dep_labels,
        )
        source_info = make_source_info(
            target_label,
            merged,
            direct_sources = code_srcs,
            direct_owned_files = direct_owned_files,
            module_name = ctx.attr.module_name,
            exports = resolved_exports,
            platform = ctx.attr.platform,
            add_sources = code_srcs,
            add_assets = lib_assets_list,
            add_lib_scopes = [scope],
            add_base_inputs = code_srcs + lib_assets_list + list(ctx.files.data),
            add_required_contracts = add_contracts,
        )
        providers = [
            DefaultInfo(
                files = depset(dedup_srcs + dedup_assets),
                runfiles = ctx.runfiles(files = dedup_srcs + dedup_assets),
            ),
            RolldownGroupInfo(
                srcs = depset(dedup_srcs),
                assets = lib_assets,
                module_name = ctx.attr.module_name,
                exports = resolved_exports,
                scope_spec = scope,
            ),
            source_info,
        ]
        if own_validations:
            providers.append(OutputGroupInfo(_validation = depset(own_validations)))
        return providers

    # prebundle = True: multi-entry/multi-chunk `<name>_prebundle/` excluding upstream deps from inputs!
    export_entry_map = build_export_entry_map(target_label, resolved_exports, pkg)
    prod_user_plugins = [p for p in validated_lib_plugins if "prod" in p.info.modes]
    check_cli_has_plugins(
        target_label,
        ctx.attr.cli,
        [(p.info.plugin, target_label) for p in prod_user_plugins],
    )

    files_by_short = {f.short_path: {"short_path": f.short_path, "exec_path": f.path} for f in code_srcs}
    for f in lib_assets_list + list(ctx.files.data) + list(ctx.files.plugin_inputs):
        if f.short_path not in files_by_short:
            files_by_short[f.short_path] = {"short_path": f.short_path, "exec_path": f.path}

    tools_by_name = merge_plugin_tools(target_label, [p.info.tools for p in prod_user_plugins])
    tool_manifest, action_tools, _ = build_tool_manifest(ctx, target_label, tools_by_name)

    oxc_lib_scope = {
        "label": target_label,
        "package_name": pkg,
        "entry": resolved_exports.get(".", ""),
        "prebundled": False,
        "module_name": ctx.attr.module_name if ctx.attr.module_name else None,
        "exports": resolved_exports,
        "prebundle_dirs": [],
        "prebundle_files": [],
        "srcs": [f.short_path for f in code_srcs],
        "assets": [f.short_path for f in lib_assets_list],
        "direct_deps": None,
        "plugins": [
            {"plugin": p.info.plugin, "options": p.options, "track_usage": p.info.track_usage}
            for p in prod_user_plugins
        ],
        "plugin_inputs": [f.short_path for f in list(ctx.files.plugin_inputs) + list(ctx.files.plugin_data)],
        "module_types": norm_module_types,
        "define": dict(ctx.attr.define),
        "jsx": effective_tsconfig.get("jsx", ""),
        "jsx_import_source": effective_tsconfig.get("jsxImportSource", ""),
        "jsx_factory": effective_tsconfig.get("jsxFactory", ""),
        "jsx_fragment_factory": effective_tsconfig.get("jsxFragmentFactory", ""),
    }

    manifest_dict = build_prebundle_manifest(
        label = target_label,
        workspace_name = "",
        package_name = pkg,
        exports = resolved_exports,
        files = [files_by_short[k] for k in sorted(files_by_short.keys())],
        plugin_tools = tool_manifest,
        scope = oxc_lib_scope,
    )
    manifest_file = ctx.actions.declare_file("_" + ctx.label.name + "_lib_manifest.json")
    ctx.actions.write(output = manifest_file, content = json.encode(manifest_dict))

    out_dir = ctx.actions.declare_directory(ctx.label.name + "_prebundle")
    # Exclude `deps` from prebundle inputs so upstream edits never invalidate this library's cache!
    action_inputs = depset(
        [manifest_file] + dedup_srcs + dedup_assets + list(ctx.files.data) + list(ctx.files.plugin_inputs) + list(ctx.files.plugin_data),
    )
    args = ctx.actions.args()
    args.add_all(prebundle_cli_args(manifest_file.path, out_dir.path, sourcemap = ctx.attr.sourcemap))
    ctx.actions.run(
        executable = ctx.attr.cli[RolldownCliInfo].exe,
        arguments = [args],
        inputs = action_inputs,
        tools = action_tools,
        outputs = [out_dir],
        mnemonic = "OxcLibrary",
        progress_message = "Pre-bundling Rolldown library %s" % ctx.label,
    )

    scope = _build_lib_scope(
        ctx = ctx,
        target_label = target_label,
        prebundled = True,
        code_srcs = code_srcs,
        lib_assets = lib_assets_list,
        validated_lib_plugins = validated_lib_plugins,
        effective_tsconfig = effective_tsconfig,
        resolved_exports = resolved_exports,
        direct_dep_labels = direct_dep_labels,
        prebundle_dirs = [out_dir.short_path],
        prebundle_files = sorted(export_entry_map.keys()),
    )
    lib_spec = struct(
        label = target_label,
        prebundle_dir = out_dir,
        export_entry_map = tuple(sorted(export_entry_map.items())),
        exports = tuple(sorted(resolved_exports.items())),
        module_name = ctx.attr.module_name,
        raw_srcs = depset(code_srcs),
        scope_spec = scope,
    )
    source_info = make_source_info(
        target_label,
        merged,
        direct_sources = code_srcs,
        direct_owned_files = direct_owned_files,
        module_name = ctx.attr.module_name,
        exports = resolved_exports,
        platform = ctx.attr.platform,
        extra_trans_assets = [lib_assets],
        add_prebundled_libs = [lib_spec],
        add_base_inputs = list(ctx.files.data),
        extra_trans_base_inputs = [lib_assets],
        add_required_contracts = add_contracts,
    )
    providers = [
        DefaultInfo(
            files = depset([out_dir]),
            runfiles = ctx.runfiles(files = [out_dir]),
        ),
        RolldownLibraryInfo(
            prebundle_dir = out_dir,
            export_entry_map = export_entry_map,
            exports = resolved_exports,
            module_name = ctx.attr.module_name,
            raw_srcs = depset(code_srcs),
            assets = lib_assets,
            scope_spec = scope,
        ),
        source_info,
    ]
    if own_validations:
        providers.append(OutputGroupInfo(_validation = depset(own_validations)))
    return providers

_rolldown_lib_rule = rule(
    doc = "Sealed JS/TS/asset library emitting `RolldownSourceInfo`, `_validation` (`OxcDepCheck`), and optional `<name>_prebundle/`.",
    implementation = _rolldown_lib_impl,
    attrs = {
        "srcs": attr.label_list(allow_files = True, default = []),
        "assets": attr.label_list(allow_files = True, default = []),
        "data": attr.label_list(allow_files = True, default = []),
        "deps": attr.label_list(default = []),
        "keep_deps": attr.label_list(default = []),
        "associates": attr.label_list(default = []),
        "export_keys": attr.string_list(default = []),
        "export_targets": attr.label_list(allow_files = True, default = []),
        "export_target_indices": attr.int_list(default = []),
        "module_name": attr.string(default = ""),
        "prebundle": attr.bool(default = False),
        "cli": attr.label(
            default = Label(DEFAULT_CLI_LABEL),
            providers = [RolldownCliInfo],
            cfg = "exec",
        ),
        "sourcemap": attr.bool(default = False),
        "rolldown_plugins": attr.label_list(providers = [RolldownPluginInfo], default = []),
        "plugin_options_json": attr.string_list(default = []),
        "plugin_inputs": attr.label_list(allow_files = True, default = []),
        "plugin_data": attr.label_list(allow_files = True, default = []),
        "tsconfig_json": attr.string(default = ""),
        "define": attr.string_dict(default = {}),
        "module_types": attr.string_dict(default = {}),
        "platform": attr.string(default = "browser", values = ["browser", "node"]),
        "depcheck": attr.bool(default = True),
        "_oxc_depcheck": attr.label(
            default = Label(OXC_DEPCHECK_BIN),
            executable = True,
            cfg = "exec",
        ),
    },
)

def rolldown_lib(
        name,
        srcs = None,
        deps = None,
        keep_deps = None,
        assets = None,
        data = None,
        exports = None,
        module_name = "",
        package_name = None,
        prebundle = False,
        cli = None,
        plugins = None,
        plugin_data = None,
        tsconfig = None,
        define = None,
        module_types = None,
        sourcemap = False,
        platform = "browser",
        depcheck = True,
        associates = None,
        tests = None,
        screenshot_tests = None,
        tags = None,
        visibility = None,
        **kwargs):
    """Declares a sealed Bazel JS/TS library with optional prebundling, `OxcDepCheck`, and generated tests."""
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
    rule_kwargs = dict(kwargs)
    if cli != None:
        rule_kwargs["cli"] = cli
    _rolldown_lib_rule(
        name = name,
        srcs = depset(srcs or []).to_list(),
        assets = depset(assets or []).to_list(),
        data = depset(data or []).to_list(),
        deps = depset(deps or []).to_list(),
        keep_deps = depset(keep_deps or []).to_list(),
        associates = depset(associates or []).to_list(),
        export_keys = lowered["keys"],
        export_targets = lowered["targets"],
        export_target_indices = lowered["target_indices"],
        module_name = resolved_mod,
        prebundle = prebundle,
        sourcemap = sourcemap,
        rolldown_plugins = parsed.labels,
        plugin_options_json = parsed.options_json,
        plugin_inputs = parsed.inputs,
        plugin_data = depset(plugin_data or []).to_list(),
        tsconfig_json = json.encode(tsconfig) if tsconfig else "",
        define = define or {},
        module_types = module_types or {},
        platform = platform,
        depcheck = depcheck,
        tags = tags,
        visibility = visibility,
        **rule_kwargs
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

def _npm_source_impl(ctx):
    out_js = ctx.actions.declare_file(ctx.label.name + ".js")
    manifest = ctx.actions.declare_file(ctx.label.name + ".npm.manifest.json")
    args = ctx.actions.args()
    args.add_all([
        "npm-fetch",
        "--package",
        ctx.attr.package,
        "--version",
        ctx.attr.version,
        "--registry",
        ctx.attr.registry,
        "--out",
        out_js.path,
        "--manifest",
        manifest.path,
    ])
    inputs = []
    if ctx.file.source_file != None:
        args.add("--source-file", ctx.file.source_file.path)
        inputs.append(ctx.file.source_file)
    ctx.actions.run(
        executable = ctx.attr._cli[RolldownCliInfo].exe,
        arguments = [args],
        inputs = depset(inputs),
        outputs = [out_js, manifest],
        mnemonic = "RolldownNpmFetch",
        progress_message = "Materializing npm package %s@%s" % (ctx.attr.package, ctx.attr.version),
    )
    return [
        DefaultInfo(files = depset([out_js])),
        NpmSourceInfo(
            package = ctx.attr.package,
            version = ctx.attr.version,
            source = out_js,
            manifest = manifest,
        ),
    ]

_npm_source_rule = rule(
    implementation = _npm_source_impl,
    attrs = {
        "package": attr.string(mandatory = True),
        "version": attr.string(mandatory = True),
        "registry": attr.string(default = "https://registry.npmjs.org"),
        "source_file": attr.label(allow_single_file = True),
        "_cli": attr.label(
            default = Label(DEFAULT_CLI_LABEL),
            providers = [RolldownCliInfo],
            cfg = "exec",
        ),
    },
)

def rolldown_npm_lib(
        name,
        package,
        version,
        source_file = None,
        registry = "https://registry.npmjs.org",
        deps = None,
        plugins = None,
        cli = None,
        visibility = None,
        tags = None):
    """Materializes a pinned npm package source and wraps it in `rolldown_lib(prebundle = True)`."""
    src_target = "_%s_npm_src" % name
    _npm_source_rule(
        name = src_target,
        package = package,
        version = version,
        registry = registry,
        source_file = source_file,
        tags = tags,
        visibility = ["//visibility:private"],
    )
    rolldown_lib(
        name = name,
        srcs = [":" + src_target],
        deps = deps,
        plugins = plugins,
        cli = cli,
        prebundle = True,
        module_name = package,
        exports = {".": ":" + src_target},
        depcheck = False,
        tags = tags,
        visibility = visibility,
    )
