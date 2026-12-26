# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Buck2 `rolldown_plugin` (`oxc_plugin`), `plugin_config`, and `rolldown_cli` rules."""

load("//buck2:providers.bzl", "RolldownCliInfo", "RolldownPluginInfo")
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

DEFAULT_CLI_LABEL = "//buck2:default_cli"

def _rolldown_plugin_impl(ctx):
    owner = "rolldown_plugin(%s)" % str(ctx.label)
    validate_plugin_definition(
        owner,
        scope = ctx.attrs.scope,
        modes = ctx.attrs.modes,
        emits_entry = ctx.attrs.emits_entry,
    )
    tsconfig = {}
    if ctx.attrs.tsconfig:
        tsconfig = validate_tsconfig(owner, json.decode(ctx.attrs.tsconfig))
    virtual_modules = list(validate_virtual_specifiers(owner, "virtual_modules", ctx.attrs.virtual_modules))
    virtual_module_prefixes = list(validate_virtual_specifiers(owner, "virtual_module_prefixes", ctx.attrs.virtual_module_prefixes))
    plugin_id = plugin_registration_spec(ctx.attrs.crate_name, ctx.attrs.plugin_struct)
    outputs = [ctx.attrs.entry] + list(ctx.attrs.srcs)
    return [
        DefaultInfo(default_outputs = outputs),
        RolldownPluginInfo(
            label = str(ctx.label),
            plugin = plugin_id,
            crate_name = ctx.attrs.crate_name,
            scope = ctx.attrs.scope,
            modes = list(ctx.attrs.modes),
            dir_output = ctx.attrs.dir_output,
            emits_entry = ctx.attrs.emits_entry,
            track_usage = ctx.attrs.track_usage,
            tsconfig = tsconfig,
            virtual_modules = virtual_modules,
            virtual_module_prefixes = virtual_module_prefixes,
            runtime_deps = list(ctx.attrs.runtime_deps),
        ),
    ]

_rolldown_plugin_rule = rule(
    impl = _rolldown_plugin_impl,
    attrs = {
        "crate_name": attrs.string(),
        "plugin_struct": attrs.string(),
        "entry": attrs.source(),
        "srcs": attrs.list(attrs.source(), default = []),
        "scope": attrs.string(default = "both"),
        "modes": attrs.list(attrs.string(), default = list(VALID_MODES)),
        "dir_output": attrs.bool(default = False),
        "emits_entry": attrs.bool(default = False),
        "track_usage": attrs.bool(default = True),
        "tsconfig": attrs.string(default = ""),
        "virtual_modules": attrs.list(attrs.string(), default = []),
        "virtual_module_prefixes": attrs.list(attrs.string(), default = []),
        "runtime_deps": attrs.list(attrs.dep(), default = []),
    },
)

def rolldown_plugin(
        name,
        crate_name,
        plugin_struct,
        entry,
        srcs = [],
        scope = "both",
        modes = None,
        dir_output = False,
        emits_entry = False,
        track_usage = True,
        tsconfig = None,
        virtual_modules = [],
        virtual_module_prefixes = [],
        runtime_deps = [],
        visibility = ["PUBLIC"]):
    """Declares a Buck2 `rolldown_plugin` / `oxc_plugin` target."""
    if scope not in VALID_SCOPES:
        fail("rolldown_plugin(%s): invalid scope %r" % (name, scope))
    tsconfig_json = json.encode(tsconfig) if tsconfig else ""
    _rolldown_plugin_rule(
        name = name,
        crate_name = crate_name,
        plugin_struct = plugin_struct,
        entry = entry,
        srcs = srcs,
        scope = scope,
        modes = list(VALID_MODES) if modes == None else modes,
        dir_output = dir_output,
        emits_entry = emits_entry,
        track_usage = track_usage,
        tsconfig = tsconfig_json,
        virtual_modules = virtual_modules,
        virtual_module_prefixes = virtual_module_prefixes,
        runtime_deps = runtime_deps,
        visibility = visibility,
    )

oxc_plugin = rolldown_plugin

def plugin_config(plugin, options = None, inputs = None, dir_output = False, inlines_static_files = False):
    """Configures per-target `options`, `inputs`, and output flags for a `rolldown_plugin` label."""
    if type(plugin) != "string":
        fail("plugin_config(): `plugin` must be a target label string, got %r" % (plugin,))
    return {
        "_is_rolldown_plugin_config": True,
        "plugin": plugin,
        "options": options or {},
        "inputs": list(inputs or []),
        "dir_output": bool(dir_output),
        "inlines_static_files": bool(inlines_static_files),
    }

def parse_plugin_entries(entries, owner_name):
    """Normalizes `plugins = [...]` into labels, JSON option strings, and inputs."""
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
        elif type(entry) == "dict" and entry.get("_is_rolldown_plugin_config"):
            labels.append(entry["plugin"])
            options_json.append(json.encode(entry["options"]))
            inputs.extend(entry["inputs"])
            if entry["dir_output"]:
                dir_output = True
            if entry["inlines_static_files"]:
                inlines_static_files = True
        else:
            fail("%s: invalid entry in `plugins`: got %r" % (owner_name, entry))
    return {
        "labels": labels,
        "options_json": options_json,
        "inputs": inputs,
        "dir_output": dir_output,
        "inlines_static_files": inlines_static_files,
    }

def validate_target_plugins(owner_label, plugin_targets, options_json, allowed_scopes):
    """Validates plugin uniqueness and scope compatibility using `//starlark:validation.bzl`."""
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
        out.append({"info": info, "options": json.decode(raw_opts)})
    validate_attached_plugins(owner_label, records, allowed_scopes)
    return out

def check_cli_has_plugins(owner_label, cli_target, required_pairs):
    """Fails fast if any required plugin is missing from `cli_target`."""
    registered = [s["plugin"] for s in cli_target[RolldownCliInfo].plugin_specs]
    validate_cli_plugins(owner_label, str(cli_target.label), registered, required_pairs)

def _rolldown_cli_impl(ctx):
    dep_specs = []
    for d in ctx.attrs.deps:
        dep_specs.extend(d[RolldownCliInfo].plugin_specs)
    direct_specs = [
        {"plugin": p[RolldownPluginInfo].plugin, "label": p[RolldownPluginInfo].label}
        for p in ctx.attrs.plugins
    ]
    ordered_specs = validate_cli_registry_specs(str(ctx.label), dep_specs, direct_specs)
    crate_ident = sanitize_rust_ident(ctx.label.package, ctx.label.name)
    reg_rs = ctx.actions.write(
        "_{}_registry.rs".format(ctx.label.name),
        render_cli_registry_rs(
            dep_crate_names = [d[RolldownCliInfo].crate_name for d in ctx.attrs.deps if d[RolldownCliInfo].crate_name],
            plugin_ids = [p[RolldownPluginInfo].plugin for p in ctx.attrs.plugins],
        ),
    )
    main_rs = ctx.actions.write(
        "_{}_main.rs".format(ctx.label.name),
        render_cli_main_rs(crate_ident),
    )
    base_runner = ctx.attrs._runner_bin[DefaultInfo].default_outputs[0]
    synth_main = ctx.actions.declare_output("_{}_synthesized_main.rs".format(ctx.label.name))
    synth_cmd = cmd_args([base_runner, "synthesize", "--out-main", synth_main.as_output()])
    for spec in ordered_specs:
        synth_cmd.add("--plugin", spec["plugin"])
    ctx.actions.run(synth_cmd, category = "rolldown_cli_synthesize")
    return [
        DefaultInfo(default_output = base_runner, other_outputs = [reg_rs, main_rs, synth_main]),
        RolldownCliInfo(
            plugin_specs = ordered_specs,
            crate_name = crate_ident,
            exe = base_runner,
        ),
    ]

rolldown_cli = rule(
    impl = _rolldown_cli_impl,
    attrs = {
        "deps": attrs.list(attrs.dep(providers = [RolldownCliInfo]), default = []),
        "plugins": attrs.list(attrs.dep(providers = [RolldownPluginInfo]), default = []),
        "_runner_bin": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_bin"),
    },
)

def _prebuilt_cli_impl(ctx):
    exe = ctx.attrs.bin[DefaultInfo].default_outputs[0]
    return [
        DefaultInfo(default_output = exe),
        RolldownCliInfo(plugin_specs = [], crate_name = "", exe = exe),
    ]

prebuilt_rolldown_cli = rule(
    impl = _prebuilt_cli_impl,
    attrs = {
        "bin": attrs.dep(),
    },
)
