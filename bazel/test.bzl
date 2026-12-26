# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Bazel `rolldown_test` rule enforcing browser-only-for-screenshots and white-box `associates`."""

load("//bazel:plugin.bzl", "DEFAULT_CLI_LABEL")
load(
    "//bazel:providers.bzl",
    "RolldownBundleInfo",
    "RolldownCliInfo",
    "RolldownLibraryInfo",
    "RolldownPageInfo",
    "RolldownSourceInfo",
    "format_label",
)
load("//starlark:manifest.bzl", "build_bundle_manifest")
load(
    "//starlark:test_policy.bzl",
    "resolve_test_env",
    "test_cli_args",
    "validate_test_args",
)

def _rolldown_test_impl(ctx):
    env = resolve_test_env(screenshot = ctx.attr.screenshot, requested_env = ctx.attr.env)
    cli_info = ctx.attr.cli[RolldownCliInfo]
    runner_exec = cli_info.exe.executable
    target_label = format_label(ctx.label)

    artifact = None
    runfile_files = [runner_exec] + list(ctx.files.srcs)
    if ctx.attr.target != None:
        t = ctx.attr.target
        if RolldownBundleInfo in t:
            artifact = t[RolldownBundleInfo].js
            runfile_files.append(artifact)
        elif RolldownPageInfo in t:
            artifact = t[RolldownPageInfo].site_dir
            runfile_files.append(artifact)
        elif RolldownLibraryInfo in t:
            artifact = t[RolldownLibraryInfo].prebundle_dir
            runfile_files.append(artifact)

    # Optional real-Rolldown test bundling when white-box `associates` or `deps` are provided.
    manifest_file = None
    extra_dep_files = []
    if ctx.attr.associates or ctx.attr.deps:
        all_files = []
        seen_sp = {}
        for f in ctx.files.srcs:
            if f.short_path not in seen_sp:
                seen_sp[f.short_path] = True
                all_files.append({"short_path": f.short_path, "exec_path": f.short_path})
        for d in list(ctx.attr.deps) + list(ctx.attr.associates):
            info = d[RolldownSourceInfo]
            # Associates expose raw sources with relaxed exports!
            if RolldownLibraryInfo in d and d in ctx.attr.associates:
                raw_files = d[RolldownLibraryInfo].raw_srcs.to_list()
                extra_dep_files.extend(raw_files)
                for f in raw_files:
                    if f.short_path not in seen_sp:
                        seen_sp[f.short_path] = True
                        all_files.append({"short_path": f.short_path, "exec_path": f.short_path})
            trans = info.transitive_sources.to_list()
            extra_dep_files.extend(trans)
            for f in trans:
                if f.short_path not in seen_sp:
                    seen_sp[f.short_path] = True
                    all_files.append({"short_path": f.short_path, "exec_path": f.short_path})
        if ctx.files.srcs:
            manifest_dict = build_bundle_manifest(
                label = target_label,
                workspace_name = "",
                package_name = ctx.label.package,
                entry = ctx.files.srcs[0].short_path,
                entries = {},
                platform = "browser",
                target = "esnext",
                define = {},
                files = all_files,
                dirs = [],
                static_files = {},
                root_libs = [],
                bundle_assets = [],
                bundle_data_files = [],
                plugin_inputs = [],
                plugin_tools = {},
                module_mappings = {},
                dts_modules = [],
                extensions = {},
                bundle_plugins = [],
                scopes = [],
                direct_prebundled_deps = [],
            )
            manifest_file = ctx.actions.declare_file("_" + ctx.label.name + "_test_manifest.json")
            ctx.actions.write(output = manifest_file, content = json.encode(manifest_dict))
            runfile_files.append(manifest_file)
            runfile_files.extend(extra_dep_files)

    cli_args = test_cli_args(
        target_label = target_label,
        env = env,
        screenshot = ctx.attr.screenshot,
        watch = ctx.attr.watch,
        manifest_path = manifest_file.short_path if manifest_file else None,
        artifact_path = artifact.short_path if artifact else None,
        test_file_paths = [f.short_path for f in ctx.files.srcs],
    )
    quoted = " ".join(["'%s'" % a.replace("'", "'\"'\"'") for a in cli_args])
    test_script = ctx.actions.declare_file(ctx.label.name + ".sh")
    ctx.actions.write(
        output = test_script,
        is_executable = True,
        content = "#!/bin/sh\nset -eu\nexec \"./%s\" %s \"$@\"\n" % (runner_exec.short_path, quoted),
    )
    return [
        DefaultInfo(
            executable = test_script,
            runfiles = ctx.runfiles(files = runfile_files).merge(cli_info.runfiles),
        ),
    ]

_rolldown_test = rule(
    implementation = _rolldown_test_impl,
    test = True,
    attrs = {
        "target": attr.label(),
        "srcs": attr.label_list(allow_files = True, default = []),
        "deps": attr.label_list(providers = [RolldownSourceInfo], default = []),
        "associates": attr.label_list(providers = [RolldownSourceInfo], default = []),
        "env": attr.string(default = ""),
        "screenshot": attr.bool(default = False),
        "watch": attr.bool(default = False),
        "cli": attr.label(
            default = Label(DEFAULT_CLI_LABEL),
            providers = [RolldownCliInfo],
            cfg = "exec",
        ),
    },
)

def rolldown_test(
        name,
        srcs = None,
        target = None,
        deps = None,
        associates = None,
        env = None,
        screenshot = False,
        watch = False,
        cli = None,
        tags = None,
        visibility = None,
        **kwargs):
    """Declares a Bazel test target enforcing `happy-dom` default and browser-only-for-screenshots."""
    resolved_env = validate_test_args(name, test_files = srcs, screenshot = screenshot, env = env)
    rule_kwargs = dict(kwargs)
    if cli != None:
        rule_kwargs["cli"] = cli
    _rolldown_test(
        name = name,
        target = target,
        srcs = srcs or [],
        deps = deps or [],
        associates = associates or [],
        env = resolved_env,
        screenshot = screenshot,
        watch = watch,
        tags = tags,
        visibility = visibility,
        **rule_kwargs
    )
