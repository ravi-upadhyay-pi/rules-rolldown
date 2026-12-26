# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Buck2 `rolldown_test` rule enforcing `happy-dom` default and browser-only-for-screenshots."""

load("//buck2:plugin.bzl", "DEFAULT_CLI_LABEL")
load(
    "//buck2:providers.bzl",
    "RolldownBundleInfo",
    "RolldownCliInfo",
    "RolldownLibraryInfo",
    "RolldownPageInfo",
    "RolldownSourceInfo",
)
load(
    "//starlark:test_policy.bzl",
    "resolve_test_env",
    "test_cli_args",
    "validate_test_args",
)

def _rolldown_test_impl(ctx):
    env = resolve_test_env(screenshot = ctx.attrs.screenshot, requested_env = ctx.attrs.env)
    runner = ctx.attrs.cli[RolldownCliInfo].exe
    artifact = None
    if ctx.attrs.target != None:
        t = ctx.attrs.target
        if RolldownBundleInfo in t:
            artifact = t[RolldownBundleInfo].js
        elif RolldownPageInfo in t:
            artifact = t[RolldownPageInfo].site_dir
        elif RolldownLibraryInfo in t:
            artifact = t[RolldownLibraryInfo].prebundle_dir

    cli_flags = test_cli_args(
        target_label = str(ctx.label),
        env = env,
        screenshot = ctx.attrs.screenshot,
        watch = ctx.attrs.watch,
    )
    cmd = cmd_args([runner] + cli_flags)
    if artifact != None:
        cmd.add("--artifact", artifact)
    for test_file in ctx.attrs.srcs:
        cmd.add("--test-file", test_file)

    hidden_inputs = []
    for a in ctx.attrs.associates:
        if RolldownLibraryInfo in a:
            hidden_inputs.extend(a[RolldownLibraryInfo].raw_srcs)
        elif RolldownSourceInfo in a:
            hidden_inputs.extend(a[RolldownSourceInfo].direct_sources)
    if hidden_inputs:
        cmd.add(cmd_args(hidden = hidden_inputs))

    providers = [
        DefaultInfo(default_output = runner),
        RunInfo(args = cmd),
    ]
    if not ctx.attrs.watch:
        providers.append(
            ExternalRunnerTestInfo(
                type = "rolldown_test",
                command = [cmd],
            ),
        )
    return providers

_rolldown_test_rule = rule(
    impl = _rolldown_test_impl,
    attrs = {
        "target": attrs.option(attrs.dep(), default = None),
        "srcs": attrs.list(attrs.source(), default = []),
        "associates": attrs.list(attrs.dep(providers = [RolldownSourceInfo]), default = []),
        "env": attrs.option(attrs.string(), default = None),
        "screenshot": attrs.bool(default = False),
        "watch": attrs.bool(default = False),
        "cli": attrs.dep(default = DEFAULT_CLI_LABEL, providers = [RolldownCliInfo]),
    },
)

def rolldown_test(
        name,
        srcs = [],
        target = None,
        associates = [],
        env = None,
        screenshot = False,
        watch = False,
        cli = None,
        visibility = ["PUBLIC"]):
    """Declares a Buck2 test target enforcing browser-only-for-screenshots policy."""
    resolved_env = validate_test_args(name, test_files = srcs, screenshot = screenshot, env = env)
    extra = {}
    if cli != None:
        extra["cli"] = cli
    _rolldown_test_rule(
        name = name,
        target = target,
        srcs = srcs,
        associates = associates,
        env = resolved_env,
        screenshot = screenshot,
        watch = watch,
        visibility = visibility,
        **extra
    )
