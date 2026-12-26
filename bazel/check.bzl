# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Metadata-only `OxcDepCheck` `_validation` action and strict-dep helpers for Bazel."""

load("//bazel:providers.bzl", "RolldownPluginInfo", "RolldownSourceInfo", "format_label")
load("//starlark:exports.bzl", "is_css_path")
load("//starlark:manifest.bzl", "build_depcheck_manifest")

OXC_DEPCHECK_BIN = "//crates/oxc_depcheck:oxc_depcheck_bin"

def validate_rolldown_deps(owner_label, deps, keep_deps):
    """Validates direct `deps` and `keep_deps`, returning `(source_deps, contract_plugins, keep_label_set)`."""
    source_deps = []
    contract_plugins = []
    dep_labels = {}
    for d in deps:
        dep_labels[d.label] = True
        if RolldownSourceInfo in d:
            source_deps.append(d)
        elif RolldownPluginInfo in d:
            pinfo = d[RolldownPluginInfo]
            if not pinfo.virtual_modules and not pinfo.virtual_module_prefixes:
                fail(
                    "%s: `rolldown_plugin` target %s in `deps` declares neither `virtual_modules` nor `virtual_module_prefixes` — attach non-virtual plugins via `plugins = [...]`" %
                    (owner_label, d.label),
                )
            contract_plugins.append(d)
        else:
            fail(
                "%s: dependency %s must provide `RolldownSourceInfo` or `RolldownPluginInfo`" %
                (owner_label, d.label),
            )
    keep_label_set = {}
    for k in keep_deps:
        if k.label not in dep_labels:
            fail("%s: `keep_deps` entry %s is not listed in `deps`" % (owner_label, k.label))
        keep_label_set[format_label(k.label)] = True
    return struct(
        source_deps = source_deps,
        contract_plugins = contract_plugins,
        keep_label_set = keep_label_set,
    )

def _source_dep_to_spec(target, is_harness_or_runtime = False, relax_exports = False):
    info = target[RolldownSourceInfo]
    return {
        "label": format_label(target.label),
        "owned_files": [f.short_path for f in info.direct_owned_files.to_list()],
        "owned_dirs": [f.short_path for f in info.direct_owned_dirs.to_list()],
        "module_mappings": dict(info.direct_module_mappings),
        "bare_modules": list(info.direct_bare_modules),
        "module_name": info.module_name if (info.module_name and not relax_exports) else None,
        "exports": {} if relax_exports else dict(info.exports),
        "virtual_modules": [],
        "virtual_module_prefixes": [],
        "is_ambient_dts": info.is_ambient_dts,
        "is_harness_or_runtime": is_harness_or_runtime,
        "is_node_module": False,
    }

def register_oxc_depcheck_action(
        ctx,
        target_label,
        direct_srcs,
        direct_assets,
        attached_plugin_infos,
        user_deps,
        keep_deps,
        implicit_runtime_deps = (),
        associates = (),
        effective_tsconfig = None,
        is_ambient_dts = False,
        platform = "browser"):
    """Registers the metadata-only `OxcDepCheck` `_validation` action (zero dep file contents in inputs)."""
    attached_vms = []
    seen_vm = {}
    attached_prefixes = []
    seen_prefix = {}
    for pinfo in attached_plugin_infos:
        for vm in pinfo.virtual_modules:
            if vm not in seen_vm:
                seen_vm[vm] = True
                attached_vms.append(vm)
        for pref in pinfo.virtual_module_prefixes:
            if pref not in seen_prefix:
                seen_prefix[pref] = True
                attached_prefixes.append(pref)

    dep_specs = []
    seen_dep_labels = {}
    for d in user_deps:
        lbl = format_label(d.label)
        if lbl in seen_dep_labels:
            continue
        seen_dep_labels[lbl] = True
        if RolldownPluginInfo in d:
            pinfo = d[RolldownPluginInfo]
            dep_specs.append({
                "label": lbl,
                "owned_files": [],
                "owned_dirs": [],
                "module_mappings": {},
                "bare_modules": [],
                "module_name": None,
                "exports": {},
                "virtual_modules": list(pinfo.virtual_modules),
                "virtual_module_prefixes": list(pinfo.virtual_module_prefixes),
                "is_ambient_dts": False,
                "is_harness_or_runtime": False,
                "is_node_module": False,
            })
        else:
            dep_specs.append(_source_dep_to_spec(d))

    for a in associates:
        lbl = format_label(a.label)
        if lbl in seen_dep_labels:
            dep_specs = [
                _source_dep_to_spec(a, relax_exports = True) if s["label"] == lbl else s
                for s in dep_specs
            ]
            continue
        seen_dep_labels[lbl] = True
        dep_specs.append(_source_dep_to_spec(a, relax_exports = True))

    for rt in implicit_runtime_deps:
        lbl = format_label(rt.label)
        if lbl in seen_dep_labels:
            continue
        seen_dep_labels[lbl] = True
        dep_specs.append(_source_dep_to_spec(rt, is_harness_or_runtime = True))

    direct_css_assets = [f for f in direct_assets if is_css_path(f.short_path)]
    manifest_dict = build_depcheck_manifest(
        label = target_label,
        workspace_name = "",
        platform = platform,
        is_ambient_dts = is_ambient_dts,
        tsconfig = effective_tsconfig,
        srcs = [{"short_path": f.short_path, "exec_path": f.path} for f in direct_srcs],
        assets = [
            {
                "short_path": f.short_path,
                "exec_path": f.path if is_css_path(f.short_path) else "",
            }
            for f in direct_assets
        ],
        attached_virtual_modules = attached_vms,
        attached_virtual_module_prefixes = attached_prefixes,
        deps = dep_specs,
        keep_deps = [format_label(k.label) for k in keep_deps],
    )
    manifest_file = ctx.actions.declare_file("_" + ctx.label.name + "_depcheck_manifest.json")
    ctx.actions.write(output = manifest_file, content = json.encode(manifest_dict))

    stamp_file = ctx.actions.declare_file(ctx.label.name + ".depcheck.ok")
    args = ctx.actions.args()
    args.add("--manifest", manifest_file)
    args.add("--stamp", stamp_file)
    ctx.actions.run(
        executable = ctx.executable._oxc_depcheck,
        arguments = [args],
        inputs = depset([manifest_file] + list(direct_srcs) + direct_css_assets),
        outputs = [stamp_file],
        mnemonic = "OxcDepCheck",
        progress_message = "Checking Oxc dependencies for %s" % ctx.label,
    )
    return stamp_file
