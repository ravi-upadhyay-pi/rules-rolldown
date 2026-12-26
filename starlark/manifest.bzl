# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Pure-Starlark manifest, CLI argument, and Rust registry source builders."""

def build_depcheck_manifest(
        label,
        workspace_name,
        platform,
        is_ambient_dts,
        tsconfig,
        srcs,
        assets,
        attached_virtual_modules,
        attached_virtual_module_prefixes,
        deps,
        keep_deps):
    """Constructs the JSON-serializable `DepCheckManifest` dict for `oxc-depcheck`."""
    ts = tsconfig or {}
    return {
        "label": label,
        "workspace_name": workspace_name,
        "platform": platform,
        "is_ambient_dts": bool(is_ambient_dts),
        "jsx": ts.get("jsx"),
        "jsx_import_source": ts.get("jsxImportSource"),
        "srcs": srcs,
        "assets": assets,
        "attached_virtual_modules": sorted(attached_virtual_modules),
        "attached_virtual_module_prefixes": sorted(attached_virtual_module_prefixes),
        "deps": deps,
        "keep_deps": list(keep_deps),
    }

def build_prebundle_manifest(
        label,
        workspace_name,
        package_name,
        exports,
        files,
        plugin_tools,
        scope,
        implicit_plugins = ()):
    """Constructs the JSON-serializable `OxcManifest` dict for `rolldown_lib(prebundle = True)`."""
    return {
        "label": label,
        "workspace_name": workspace_name,
        "package_name": package_name,
        "entry": "",
        "entries": {},
        "exports": dict(exports),
        "platform": "browser",
        "target": "esnext",
        "define": {},
        "files": list(files),
        "dirs": [],
        "static_files": {},
        "root_libs": [],
        "bundle_assets": [],
        "bundle_data_files": [],
        "plugin_inputs": [],
        "plugin_tools": dict(plugin_tools),
        "module_mappings": {},
        "dts_modules": [],
        "extensions": {},
        "bundle_plugins": list(implicit_plugins),
        "scopes": [scope],
        "direct_prebundled_deps": [],
    }

def build_bundle_manifest(
        label,
        workspace_name,
        package_name,
        entry,
        entries,
        platform,
        target,
        define,
        files,
        dirs,
        static_files,
        root_libs,
        bundle_assets,
        bundle_data_files,
        plugin_inputs,
        plugin_tools,
        module_mappings,
        dts_modules,
        extensions,
        bundle_plugins,
        scopes,
        direct_prebundled_deps):
    """Constructs the JSON-serializable `OxcManifest` dict for `rolldown_bundle` and `rolldown_dev`."""
    return {
        "label": label,
        "workspace_name": workspace_name,
        "package_name": package_name,
        "entry": entry,
        "entries": dict(entries),
        "exports": {},
        "platform": platform,
        "target": target,
        "define": dict(define),
        "files": list(files),
        "dirs": list(dirs),
        "static_files": dict(static_files),
        "root_libs": list(root_libs),
        "bundle_assets": list(bundle_assets),
        "bundle_data_files": list(bundle_data_files),
        "plugin_inputs": list(plugin_inputs),
        "plugin_tools": dict(plugin_tools),
        "module_mappings": dict(module_mappings),
        "dts_modules": list(dts_modules),
        "extensions": dict(extensions),
        "bundle_plugins": list(bundle_plugins),
        "scopes": list(scopes),
        "direct_prebundled_deps": list(direct_prebundled_deps),
    }

def prebundle_cli_args(manifest_path, out_dir_path, sourcemap = False):
    """Builds CLI arguments for `rolldown-runner bundle --build-mode lib`."""
    args = [
        "bundle",
        "--manifest",
        manifest_path,
        "--out",
        out_dir_path,
        "--format",
        "esm",
        "--external-deps",
        "--dir-output",
        "--chunks",
        "--build-mode",
        "lib",
    ]
    if sourcemap:
        args.append("--sourcemap")
    return args

def bundle_cli_args(
        manifest_path,
        out_path,
        format = "esm",
        build_mode = "bundle",
        minify = False,
        chunks = False,
        dir_output = False,
        copy_static_files = False,
        sourcemap = False,
        dev_mode = False):
    """Builds CLI arguments for `rolldown-runner bundle`."""
    args = [
        "bundle",
        "--manifest",
        manifest_path,
        "--out",
        out_path,
        "--format",
        format,
        "--build-mode",
        build_mode,
    ]
    if minify:
        args.append("--minify")
    if chunks:
        args.append("--chunks")
    if dir_output:
        args.append("--dir-output")
    if dir_output and copy_static_files:
        args.append("--copy-static-files")
    if sourcemap:
        args.append("--sourcemap")
    if dev_mode:
        args.append("--dev-mode")
    return args

def plugin_registration_spec(crate_name, plugin_struct):
    """Formats a canonical Rust type path `crate_name::PluginStruct`."""
    if "::" in plugin_struct:
        return plugin_struct
    return "%s::%s" % (crate_name, plugin_struct)

def render_cli_registry_rs(dep_crate_names, plugin_ids):
    """Renders Rust source registering composable CLI dependencies and plugins."""
    arg_name = "registry" if (dep_crate_names or plugin_ids) else "_registry"
    lines = [
        "// Generated by rules-rolldown.",
        "pub fn register(%s: &mut rolldown_runner::PluginRegistry) -> anyhow::Result<()> {" % arg_name,
    ]
    for dep_crate in dep_crate_names:
        lines.append("    %s::register(registry)?;" % dep_crate)
    for pid in plugin_ids:
        escaped = pid.replace("\\", "\\\\").replace("\"", "\\\"")
        lines.append("    registry.register::<%s>(\"%s\")?;" % (pid, escaped))
    lines.extend(["    Ok(())", "}", ""])
    return "\n".join(lines)

def render_cli_main_rs(registry_crate_name):
    """Renders Rust `main.rs` linking a `rolldown_cli` registry into `rolldown_runner::cli_main`."""
    return "\n".join([
        "// Generated by rules-rolldown.",
        "fn main() -> anyhow::Result<()> {",
        "    let mut registry = rolldown_runner::PluginRegistry::new();",
        "    %s::register(&mut registry)?;" % registry_crate_name,
        "    rolldown_runner::cli_main(registry)",
        "}",
        "",
    ])

def sanitize_rust_ident(pkg, name):
    """Derives a deterministic valid Rust crate identifier from `(pkg, name)`."""
    chars = []
    for i in range(len(name)):
        c = name[i]
        if c.isalnum() or c == "_":
            chars.append(c)
        else:
            chars.append("_")
    clean = "".join(chars)[:24]
    alphabet = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~"
    h = 2166136261
    key = "%s:%s" % (pkg, name)
    for i in range(len(key)):
        idx = alphabet.find(key[i])
        code = (idx + 32) if idx >= 0 else 0
        h = ((h ^ code) * 16777619) % 4294967296
    return "rdcli_%s_%x" % (clean, h)
