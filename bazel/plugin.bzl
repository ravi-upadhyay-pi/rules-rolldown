# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Bazel `rolldown_plugin` (`oxc_plugin`), `plugin_config`, and composable `rolldown_cli` rules."""

load("@rules_cc//cc/common:cc_info.bzl", "CcInfo")
load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_common", "rust_library")
load("//bazel:providers.bzl", "RolldownCliInfo", "RolldownPluginInfo", "format_label")
load("//starlark:graph.bzl", "validate_cli_registry_specs")
load(
    "//starlark:manifest.bzl",
    "plugin_registration_spec",
    "render_cli_main_rs",
    "render_cli_registry_rs",
    "sanitize_rust_ident",
)
load(
    "//starlark:validation.bzl",
    "VALID_MODES",
    "VALID_SCOPES",
    "validate_attached_plugins",
    "validate_cli_plugins",
    "validate_plugin_definition",
    "validate_tsconfig",
    "validate_virtual_specifiers",
)

CrateInfo = rust_common.crate_info
DepInfo = rust_common.dep_info

DEFAULT_CLI_LABEL = "//bazel:default_cli"
_RUNNER_LIB_LABEL = "//crates/rolldown_runner:rolldown_runner"
_ANYHOW_LABEL = "@crates//:anyhow"

def _rolldown_plugin_impl(ctx):
    validate_plugin_definition(
        "rolldown_plugin(%s)" % ctx.label,
        scope = ctx.attr.scope,
        modes = ctx.attr.modes,
        emits_entry = ctx.attr.emits_entry,
    )
    tsconfig = {}
    if ctx.attr.tsconfig:
        tsconfig = validate_tsconfig("rolldown_plugin(%s)" % ctx.label, json.decode(ctx.attr.tsconfig))
    virtual_modules = validate_virtual_specifiers(
        "rolldown_plugin(%s)" % ctx.label,
        "virtual_modules",
        ctx.attr.virtual_modules,
    )
    virtual_module_prefixes = validate_virtual_specifiers(
        "rolldown_plugin(%s)" % ctx.label,
        "virtual_module_prefixes",
        ctx.attr.virtual_module_prefixes,
    )
    crate = ctx.attr.crate
    crate_name = crate[CrateInfo].name
    plugin_id = plugin_registration_spec(crate_name, ctx.attr.plugin)
    providers = [
        DefaultInfo(files = crate[DefaultInfo].files),
        RolldownPluginInfo(
            label = format_label(ctx.label),
            plugin = plugin_id,
            crate_name = crate_name,
            scope = ctx.attr.scope,
            modes = tuple(ctx.attr.modes),
            tools = {name: target for target, name in ctx.attr.tools.items()},
            dir_output = ctx.attr.dir_output,
            emits_entry = ctx.attr.emits_entry,
            track_usage = ctx.attr.track_usage,
            tsconfig = tsconfig,
            virtual_modules = virtual_modules,
            virtual_module_prefixes = virtual_module_prefixes,
            runtime_deps = tuple(ctx.attr.runtime_deps),
        ),
    ]
    for p in (CrateInfo, DepInfo, CcInfo):
        if p in crate:
            providers.append(crate[p])
    return providers

_rolldown_plugin_rule = rule(
    doc = "Declares a Rolldown plugin target forwarding Rust crate providers and `RolldownPluginInfo`.",
    implementation = _rolldown_plugin_impl,
    attrs = {
        "crate": attr.label(
            mandatory = True,
            providers = [CrateInfo, DepInfo],
        ),
        "plugin": attr.string(mandatory = True),
        "scope": attr.string(default = "both", values = list(VALID_SCOPES)),
        "modes": attr.string_list(default = list(VALID_MODES)),
        "runtime_deps": attr.label_list(default = []),
        "tools": attr.label_keyed_string_dict(
            allow_files = True,
            cfg = "exec",
            default = {},
        ),
        "dir_output": attr.bool(default = False),
        "emits_entry": attr.bool(default = False),
        "track_usage": attr.bool(default = True),
        "tsconfig": attr.string(default = ""),
        "virtual_modules": attr.string_list(default = []),
        "virtual_module_prefixes": attr.string_list(default = []),
    },
)

def rolldown_plugin(
        name,
        crate,
        plugin,
        scope = "both",
        modes = None,
        runtime_deps = None,
        tools = None,
        dir_output = False,
        emits_entry = False,
        track_usage = True,
        tsconfig = None,
        virtual_modules = None,
        virtual_module_prefixes = None,
        **kwargs):
    """Declares a reusable Bazel `rolldown_plugin` target for `rolldown_cli`, `rolldown_lib`, and `rolldown_bundle`."""
    tool_map = {}
    for tool_name, target in (tools or {}).items():
        if target in tool_map:
            fail("rolldown_plugin(%s): duplicate tool target %r for %r and %r" % (name, target, tool_map[target], tool_name))
        tool_map[target] = tool_name
    tsconfig_json = ""
    if tsconfig != None:
        if type(tsconfig) != "dict":
            fail("rolldown_plugin(%s): `tsconfig` must be a dict, got %r" % (name, tsconfig))
        if tsconfig:
            tsconfig_json = json.encode(tsconfig)
    _rolldown_plugin_rule(
        name = name,
        crate = crate,
        plugin = plugin,
        scope = scope,
        modes = list(VALID_MODES) if modes == None else modes,
        runtime_deps = runtime_deps or [],
        tools = tool_map,
        dir_output = dir_output,
        emits_entry = emits_entry,
        track_usage = track_usage,
        tsconfig = tsconfig_json,
        virtual_modules = virtual_modules or [],
        virtual_module_prefixes = virtual_module_prefixes or [],
        **kwargs
    )

oxc_plugin = rolldown_plugin

def plugin_config(plugin, options = None, inputs = None, dir_output = False, inlines_static_files = False):
    """Configures per-target `options`, `inputs`, and output flags for a `rolldown_plugin` label."""
    if type(plugin) != "string":
        fail("plugin_config(): `plugin` must be a target label string, got %r" % (plugin,))
    return struct(
        _is_rolldown_plugin_config = True,
        plugin = plugin,
        options = options or {},
        inputs = list(inputs or []),
        dir_output = bool(dir_output),
        inlines_static_files = bool(inlines_static_files),
    )

def parse_plugin_entries(entries, owner_name):
    """Normalizes `plugins = [...]` (label strings, `plugin_config(...)` structs, or nested lists)."""
    flat = []
    for item in (entries or []):
        if type(item) in ("list", "tuple"):
            flat.extend(item)
        else:
            flat.append(item)
    labels = []
    options_json = []
    inputs = []
    dir_output = False
    inlines_static_files = False
    for entry in flat:
        if type(entry) == "string":
            labels.append(entry)
            options_json.append("{}")
        elif hasattr(entry, "_is_rolldown_plugin_config"):
            labels.append(entry.plugin)
            options_json.append(json.encode(entry.options))
            inputs.extend(entry.inputs)
            if entry.dir_output:
                dir_output = True
            if entry.inlines_static_files:
                inlines_static_files = True
        else:
            fail(
                "%s: invalid entry in `plugins`: expected a `rolldown_plugin` target label or `plugin_config(...)`, got %r" %
                (owner_name, entry),
            )
    return struct(
        labels = labels,
        options_json = options_json,
        inputs = depset(inputs).to_list(),
        dir_output = dir_output,
        inlines_static_files = inlines_static_files,
    )

def validate_target_plugins(owner_label, plugin_targets, options_json, allowed_scopes):
    """Validates plugin scope and uniqueness, returning `(info, options)` structs."""
    if len(plugin_targets) != len(options_json):
        fail("%s: internal error: plugins/options length mismatch" % owner_label)
    records = []
    out = []
    for target, raw_opts in zip(plugin_targets, options_json):
        info = target[RolldownPluginInfo]
        records.append({
            "plugin": info.plugin,
            "label": info.label,
            "scope": info.scope,
        })
        out.append(struct(info = info, options = json.decode(raw_opts), options_json = raw_opts))
    validate_attached_plugins(owner_label, records, allowed_scopes)
    return out

def check_cli_has_plugins(owner_label, cli_target, required_pairs):
    """Fails fast at analysis time if any required plugin is missing from `cli_target`."""
    registered = [s.plugin for s in cli_target[RolldownCliInfo].plugin_specs.to_list()]
    validate_cli_plugins(owner_label, format_label(cli_target.label), registered, required_pairs)

def merge_plugin_tools(owner_label, tool_dicts):
    """Merges `{tool_name: Target}` dicts, failing fast on conflicting tool targets."""
    merged = {}
    for d in tool_dicts:
        for name, target in d.items():
            prev = merged.get(name)
            if prev != None and prev.label != target.label:
                fail(
                    "%s: conflicting targets for plugin tool %r: %s vs %s" %
                    (owner_label, name, prev.label, target.label),
                )
            merged[name] = target
    return merged

def build_tool_manifest(ctx, owner_label, tools_by_name, use_short_path = False):
    """Resolves `{tool_name: Target}` into `(tool_manifest_dict, action_tools_list, runfiles)`."""
    tool_manifest = {}
    action_tools = []
    tool_runfiles = ctx.runfiles()
    for tool_name in sorted(tools_by_name.keys()):
        target = tools_by_name[tool_name]
        ftr = target[DefaultInfo].files_to_run
        if ftr.executable != None:
            primary = ftr.executable
            action_tools.append(ftr)
        else:
            files = target.files.to_list()
            if not files:
                fail("%s: plugin tool %r (%s) produced no files" % (owner_label, tool_name, target.label))
            primary = files[0]
            action_tools.extend(files)
        tool_manifest[tool_name] = {
            "short_path": primary.short_path,
            "exec_path": primary.short_path if use_short_path else primary.path,
        }
        tool_runfiles = tool_runfiles.merge(ctx.runfiles(transitive_files = target.files))
        tool_runfiles = tool_runfiles.merge(target[DefaultInfo].default_runfiles)
    return tool_manifest, action_tools, tool_runfiles

def _cli_specs_from_targets(owner_label, dep_targets, plugin_targets):
    dep_specs = []
    for dep in dep_targets:
        for s in dep[RolldownCliInfo].plugin_specs.to_list():
            dep_specs.append({"plugin": s.plugin, "label": s.label})
    direct_specs = []
    for p in plugin_targets:
        info = p[RolldownPluginInfo]
        direct_specs.append({"plugin": info.plugin, "label": info.label})
    validate_cli_registry_specs(format_label(owner_label), dep_specs, direct_specs)
    return depset(
        [struct(plugin = s["plugin"], label = s["label"]) for s in direct_specs],
        transitive = [d[RolldownCliInfo].plugin_specs for d in dep_targets],
    )

def _rolldown_cli_registry_src_impl(ctx):
    _cli_specs_from_targets(ctx.label, ctx.attr.deps, ctx.attr.plugins)
    out = ctx.actions.declare_file(ctx.attr.out_name)
    content = render_cli_registry_rs(
        dep_crate_names = [d[RolldownCliInfo].crate_name for d in ctx.attr.deps if d[RolldownCliInfo].crate_name],
        plugin_ids = [p[RolldownPluginInfo].plugin for p in ctx.attr.plugins],
    )
    ctx.actions.write(output = out, content = content)
    return [DefaultInfo(files = depset([out]))]

_rolldown_cli_registry_src_rule = rule(
    implementation = _rolldown_cli_registry_src_impl,
    attrs = {
        "out_name": attr.string(mandatory = True),
        "deps": attr.label_list(providers = [RolldownCliInfo], default = []),
        "plugins": attr.label_list(providers = [RolldownPluginInfo], default = []),
    },
)

def _rolldown_cli_main_src_impl(ctx):
    out = ctx.actions.declare_file(ctx.attr.out_name)
    ctx.actions.write(output = out, content = render_cli_main_rs(ctx.attr.registry_crate_name))
    return [DefaultInfo(files = depset([out]))]

_rolldown_cli_main_src_rule = rule(
    implementation = _rolldown_cli_main_src_impl,
    attrs = {
        "out_name": attr.string(mandatory = True),
        "registry_crate_name": attr.string(mandatory = True),
    },
)

def _rolldown_cli_impl(ctx):
    specs = _cli_specs_from_targets(ctx.label, ctx.attr.deps, ctx.attr.plugins)
    reg = ctx.attr.registry
    bin_info = ctx.attr.bin[DefaultInfo]
    providers = [
        DefaultInfo(files = bin_info.files, runfiles = bin_info.default_runfiles),
        RolldownCliInfo(
            plugin_specs = specs,
            crate_name = reg[CrateInfo].name,
            exe = bin_info.files_to_run,
            runfiles = bin_info.default_runfiles,
        ),
    ]
    for p in (CrateInfo, DepInfo, CcInfo):
        if p in reg:
            providers.append(reg[p])
    return providers

_rolldown_cli_rule = rule(
    doc = "Composable Rolldown plugin factory registry exposing `RolldownCliInfo` and Rust crate providers.",
    implementation = _rolldown_cli_impl,
    attrs = {
        "registry": attr.label(mandatory = True, providers = [CrateInfo, DepInfo]),
        "deps": attr.label_list(providers = [RolldownCliInfo], default = []),
        "plugins": attr.label_list(providers = [RolldownPluginInfo], default = []),
        "bin": attr.label(mandatory = True, executable = True, cfg = "target"),
    },
)

def _prebuilt_cli_impl(ctx):
    bin_info = ctx.attr.bin[DefaultInfo]
    return [
        DefaultInfo(files = bin_info.files, runfiles = bin_info.default_runfiles),
        RolldownCliInfo(
            plugin_specs = depset(),
            crate_name = "",
            exe = bin_info.files_to_run,
            runfiles = bin_info.default_runfiles,
        ),
    ]

prebuilt_rolldown_cli = rule(
    doc = "Wraps the default prebuilt `rolldown-runner` binary as a `RolldownCliInfo` provider.",
    implementation = _prebuilt_cli_impl,
    attrs = {
        "bin": attr.label(mandatory = True, executable = True, cfg = "target"),
    },
)

def rolldown_cli(name, plugins = None, deps = None, visibility = None, testonly = False, tags = None):
    """Declares a composable `rolldown_cli` binary linking all registered plugins once per app."""
    cli_deps = list(deps or [])
    cli_plugins = list(plugins or [])
    for p in cli_plugins:
        if type(p) != "string":
            fail("rolldown_cli(%s): `plugins` must contain `rolldown_plugin` target labels, got %r" % (name, p))
    crate_ident = sanitize_rust_ident(native.package_name(), name)
    reg_src = "_%s_registry_src" % name
    reg_lib = crate_ident
    _rolldown_cli_registry_src_rule(
        name = reg_src,
        out_name = "_%s_registry.rs" % name,
        deps = cli_deps,
        plugins = cli_plugins,
        testonly = testonly,
        tags = tags,
        visibility = ["//visibility:private"],
    )
    rust_library(
        name = reg_lib,
        srcs = [":" + reg_src],
        edition = "2021",
        deps = [Label(_RUNNER_LIB_LABEL), Label(_ANYHOW_LABEL)] + cli_deps + cli_plugins,
        testonly = testonly,
        tags = tags,
        visibility = ["//visibility:private"],
    )
    main_src = "_%s_main_src" % name
    bin_name = "_%s_bin" % name
    _rolldown_cli_main_src_rule(
        name = main_src,
        out_name = "_%s_main.rs" % name,
        registry_crate_name = crate_ident,
        testonly = testonly,
        tags = tags,
        visibility = ["//visibility:private"],
    )
    rust_binary(
        name = bin_name,
        srcs = [":" + main_src],
        edition = "2021",
        deps = [Label(_RUNNER_LIB_LABEL), ":" + reg_lib, Label(_ANYHOW_LABEL)],
        testonly = testonly,
        tags = tags,
        visibility = ["//visibility:private"],
    )
    _rolldown_cli_rule(
        name = name,
        registry = ":" + reg_lib,
        deps = cli_deps,
        plugins = cli_plugins,
        bin = ":" + bin_name,
        testonly = testonly,
        tags = tags,
        visibility = visibility,
    )
