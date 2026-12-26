load(":common.bzl", "collect_lib_graph", "plugin_registration_spec", "resolve_test_env")
load(":providers.bzl", "NpmSourceInfo", "OxcPluginInfo", "RolldownBundleInfo", "RolldownLibInfo")

def _rolldown_plugin_rlib_impl(ctx):
    out = ctx.actions.declare_output("librolldown_plugin.rlib")
    cmd = cmd_args([
        "rustc",
        "--edition",
        "2021",
        "--crate-type",
        "lib",
        "--crate-name",
        "rolldown_plugin",
        "-o",
        out.as_output(),
        ctx.attrs.src,
    ])
    ctx.actions.run(cmd, category = "rustc_rolldown_plugin")
    return [DefaultInfo(default_output = out)]

rolldown_plugin_rlib_rule = rule(
    impl = _rolldown_plugin_rlib_impl,
    attrs = {
        "src": attrs.source(),
    },
)

def _rolldown_runner_rlib_impl(ctx):
    out = ctx.actions.declare_output("librolldown_runner.rlib")
    plugin_rlib = ctx.attrs.plugin_rlib[DefaultInfo].default_outputs[0]
    cmd = cmd_args([
        "rustc",
        "--edition",
        "2021",
        "--crate-type",
        "lib",
        "--crate-name",
        "rolldown_runner",
        "--extern",
        cmd_args("rolldown_plugin=", plugin_rlib, delimiter = ""),
        "-o",
        out.as_output(),
        ctx.attrs.src,
    ])
    ctx.actions.run(cmd, category = "rustc_rolldown_runner_lib")
    return [DefaultInfo(default_output = out)]

rolldown_runner_rlib_rule = rule(
    impl = _rolldown_runner_rlib_impl,
    attrs = {
        "src": attrs.source(),
        "plugin_rlib": attrs.dep(),
    },
)

def _rolldown_runner_bin_impl(ctx):
    out = ctx.actions.declare_output("rolldown-runner")
    plugin_rlib = ctx.attrs.plugin_rlib[DefaultInfo].default_outputs[0]
    runner_rlib = ctx.attrs.runner_rlib[DefaultInfo].default_outputs[0]
    cmd = cmd_args([
        "rustc",
        "--edition",
        "2021",
        "--crate-type",
        "bin",
        "--crate-name",
        "rolldown_runner",
        "--extern",
        cmd_args("rolldown_plugin=", plugin_rlib, delimiter = ""),
        "--extern",
        cmd_args("rolldown_runner=", runner_rlib, delimiter = ""),
        "-L",
        cmd_args(plugin_rlib, format = "dependency={}", parent = 1),
        "-o",
        out.as_output(),
        ctx.attrs.src,
    ])
    ctx.actions.run(cmd, category = "rustc_rolldown_runner_bin")
    return [DefaultInfo(default_output = out), RunInfo(args = cmd_args(out))]

rolldown_runner_bin_rule = rule(
    impl = _rolldown_runner_bin_impl,
    attrs = {
        "src": attrs.source(),
        "plugin_rlib": attrs.dep(),
        "runner_rlib": attrs.dep(),
    },
)

def _oxc_plugin_impl(ctx):
    plugin_rlib = ctx.attrs._plugin_rlib[DefaultInfo].default_outputs[0]
    out = ctx.actions.declare_output("lib{}.rlib".format(ctx.attrs.crate_name))
    cmd = cmd_args([
        "rustc",
        "--edition",
        "2021",
        "--crate-type",
        "lib",
        "--crate-name",
        ctx.attrs.crate_name,
        "--extern",
        cmd_args("rolldown_plugin=", plugin_rlib, delimiter = ""),
        "-o",
        out.as_output(),
        ctx.attrs.entry,
    ])
    cmd.add(cmd_args(hidden = ctx.attrs.srcs))
    ctx.actions.run(cmd, category = "oxc_plugin")
    return [
        DefaultInfo(default_output = out),
        OxcPluginInfo(
            name = ctx.label.name,
            crate_name = ctx.attrs.crate_name,
            plugin_struct = ctx.attrs.plugin_struct,
            rlib = out,
        ),
    ]

oxc_plugin_rule = rule(
    impl = _oxc_plugin_impl,
    attrs = {
        "crate_name": attrs.string(),
        "plugin_struct": attrs.string(),
        "entry": attrs.source(),
        "srcs": attrs.list(attrs.source(), default = []),
        "_plugin_rlib": attrs.dep(default = "//crates/rolldown_plugin:rolldown_plugin_rlib"),
    },
)

def _synthesize_runner_binary(ctx, plugins):
    """Synthesizes all oxc_plugin crates into a single CLI binary.

    When no plugins are attached, reuses the prebuilt default runner binary.
    """
    base_runner = ctx.attrs._runner_bin[DefaultInfo].default_outputs[0]
    if not plugins:
        return base_runner

    plugin_rlib = ctx.attrs._plugin_rlib[DefaultInfo].default_outputs[0]
    runner_rlib = ctx.attrs._runner_rlib[DefaultInfo].default_outputs[0]

    main_rs = ctx.actions.declare_output("{}_synthesized_main.rs".format(ctx.label.name))
    synth_cmd = cmd_args([
        base_runner,
        "synthesize",
        "--out-main",
        main_rs.as_output(),
    ])
    for plugin in plugins:
        synth_cmd.add("--plugin", plugin_registration_spec(plugin))
    ctx.actions.run(synth_cmd, category = "rolldown_synthesize_main")

    synth_bin = ctx.actions.declare_output("{}_rolldown_runner".format(ctx.label.name))
    rustc_cmd = cmd_args([
        "rustc",
        "--edition",
        "2021",
        "--crate-type",
        "bin",
        "--crate-name",
        "{}_runner".format(ctx.label.name.replace("-", "_")),
        "--extern",
        cmd_args("rolldown_plugin=", plugin_rlib, delimiter = ""),
        "--extern",
        cmd_args("rolldown_runner=", runner_rlib, delimiter = ""),
        "-L",
        cmd_args(plugin_rlib, format = "dependency={}", parent = 1),
    ])
    for plugin in plugins:
        rustc_cmd.add(
            "--extern",
            cmd_args("{}=".format(plugin.crate_name), plugin.rlib, delimiter = ""),
        )
    rustc_cmd.add("-o", synth_bin.as_output(), main_rs)
    ctx.actions.run(rustc_cmd, category = "rolldown_synthesize_bin")
    return synth_bin

def _npm_source_impl(ctx):
    runner = ctx.attrs._runner_bin[DefaultInfo].default_outputs[0]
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

npm_source_rule = rule(
    impl = _npm_source_impl,
    attrs = {
        "package": attrs.string(),
        "version": attrs.string(),
        "registry": attrs.string(default = "https://registry.npmjs.org"),
        "source_file": attrs.option(attrs.source(), default = None),
        "_runner_bin": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_bin"),
    },
)

def _rolldown_lib_impl(ctx):
    dep_infos = [dep[RolldownLibInfo] for dep in ctx.attrs.deps]
    self_plugins = [p[OxcPluginInfo] for p in ctx.attrs.plugins]
    graph = collect_lib_graph(dep_infos, self_plugins)
    pkg_name = ctx.attrs.package_name if ctx.attrs.package_name else ctx.label.name

    # prebundle = False: transparent raw dependency, zero build action overhead.
    if not ctx.attrs.prebundle:
        combined_raw = list(graph.raw_srcs)
        seen = {s.short_path: True for s in combined_raw}
        for src in ctx.attrs.srcs:
            if src.short_path not in seen:
                seen[src.short_path] = True
                combined_raw.append(src)
        return [
            DefaultInfo(default_outputs = combined_raw),
            RolldownLibInfo(
                name = ctx.label.name,
                package_name = pkg_name,
                prebundled = False,
                mjs = None,
                manifest = None,
                raw_srcs = list(ctx.attrs.srcs),
                transitive_raw_srcs = combined_raw,
                transitive_prebundled = graph.prebundled,
                externals = graph.externals,
                plugins = graph.plugins,
            ),
        ]

    # prebundle = True: compile a cached .mjs boundary with dependencies externalized.
    runner = _synthesize_runner_binary(ctx, graph.plugins)
    out_mjs = ctx.actions.declare_output("{}.mjs".format(ctx.label.name))
    manifest = ctx.actions.declare_output("{}.manifest.json".format(ctx.label.name))

    cmd = cmd_args([
        runner,
        "prebundle",
        "--name",
        ctx.label.name,
        "--package-name",
        pkg_name,
        "--mode",
        ctx.attrs.mode,
        "--out",
        out_mjs.as_output(),
        "--manifest",
        manifest.as_output(),
    ])

    all_srcs = list(graph.raw_srcs)
    seen_src = {s.short_path: True for s in all_srcs}
    for src in ctx.attrs.srcs:
        if src.short_path not in seen_src:
            seen_src[src.short_path] = True
            all_srcs.append(src)
    for src in all_srcs:
        cmd.add("--src", src)

    # All dependencies remain external so shared deps like react are never
    # bundled into intermediate .mjs layers.
    for ext in graph.externals:
        cmd.add("--external", ext)

    ctx.actions.run(cmd, category = "rolldown_prebundle")

    self_entry = struct(package_name = pkg_name, mjs = out_mjs)
    next_prebundled = list(graph.prebundled) + [self_entry]
    next_externals = list(graph.externals)
    if pkg_name not in next_externals:
        next_externals.append(pkg_name)

    return [
        DefaultInfo(default_output = out_mjs, other_outputs = [manifest]),
        RolldownLibInfo(
            name = ctx.label.name,
            package_name = pkg_name,
            prebundled = True,
            mjs = out_mjs,
            manifest = manifest,
            raw_srcs = [],
            transitive_raw_srcs = [],
            transitive_prebundled = next_prebundled,
            externals = next_externals,
            plugins = graph.plugins,
        ),
    ]

rolldown_lib_rule = rule(
    impl = _rolldown_lib_impl,
    attrs = {
        "srcs": attrs.list(attrs.source(), default = []),
        "deps": attrs.list(attrs.dep(providers = [RolldownLibInfo]), default = []),
        "plugins": attrs.list(attrs.dep(providers = [OxcPluginInfo]), default = []),
        "prebundle": attrs.bool(default = False),
        "package_name": attrs.option(attrs.string(), default = None),
        "mode": attrs.string(default = "dev"),
        "_runner_bin": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_bin"),
        "_plugin_rlib": attrs.dep(default = "//crates/rolldown_plugin:rolldown_plugin_rlib"),
        "_runner_rlib": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_rlib"),
    },
)

def _rolldown_bundle_impl(ctx):
    dep_infos = [dep[RolldownLibInfo] for dep in ctx.attrs.deps]
    self_plugins = [p[OxcPluginInfo] for p in ctx.attrs.plugins]
    graph = collect_lib_graph(dep_infos, self_plugins)
    runner = _synthesize_runner_binary(ctx, graph.plugins)

    out_mjs = ctx.actions.declare_output("{}.mjs".format(ctx.label.name))
    html_out = ctx.actions.declare_output("index.html")
    manifest = ctx.actions.declare_output("{}.manifest.json".format(ctx.label.name))

    cmd = cmd_args([
        runner,
        "bundle",
        "--name",
        ctx.label.name,
        "--entry",
        ctx.attrs.entry,
        "--mode",
        ctx.attrs.mode,
        "--minify",
        "true" if ctx.attrs.minify else "false",
        "--out",
        out_mjs.as_output(),
        "--html-out",
        html_out.as_output(),
        "--manifest",
        manifest.as_output(),
    ])

    linked_packages = []
    for entry in graph.prebundled:
        linked_packages.append(entry.package_name)
        cmd.add(
            "--prebundled",
            cmd_args("{}=".format(entry.package_name), entry.mjs, delimiter = ""),
        )

    for src in graph.raw_srcs:
        cmd.add("--src", src)

    ctx.actions.run(cmd, category = "rolldown_bundle")

    return [
        DefaultInfo(default_output = out_mjs, other_outputs = [html_out, manifest]),
        RolldownBundleInfo(
            name = ctx.label.name,
            entry = ctx.attrs.entry,
            mjs = out_mjs,
            html = html_out,
            manifest = manifest,
            linked_packages = linked_packages,
        ),
    ]

# Intentionally has NO `srcs` attribute: rolldown_bundle only accepts rolldown_lib deps.
rolldown_bundle_rule = rule(
    impl = _rolldown_bundle_impl,
    attrs = {
        "entry": attrs.string(),
        "deps": attrs.list(attrs.dep(providers = [RolldownLibInfo]), default = []),
        "plugins": attrs.list(attrs.dep(providers = [OxcPluginInfo]), default = []),
        "mode": attrs.string(default = "prod"),
        "minify": attrs.bool(default = False),
        "_runner_bin": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_bin"),
        "_plugin_rlib": attrs.dep(default = "//crates/rolldown_plugin:rolldown_plugin_rlib"),
        "_runner_rlib": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_rlib"),
    },
)

def _rolldown_test_impl(ctx):
    env = resolve_test_env(ctx.attrs.screenshot, ctx.attrs.env)
    runner = ctx.attrs._runner_bin[DefaultInfo].default_outputs[0]

    artifact = None
    target_dep = ctx.attrs.target
    if RolldownBundleInfo in target_dep:
        artifact = target_dep[RolldownBundleInfo].mjs
    elif RolldownLibInfo in target_dep and target_dep[RolldownLibInfo].prebundled:
        artifact = target_dep[RolldownLibInfo].mjs

    cmd = cmd_args([
        runner,
        "test",
        "--target",
        str(ctx.label),
        "--env",
        env,
        "--screenshot",
        "true" if ctx.attrs.screenshot else "false",
        "--watch",
        "true" if ctx.attrs.watch else "false",
    ])
    if artifact != None:
        cmd.add("--artifact", artifact)
    for test_file in ctx.attrs.test_files:
        cmd.add("--test-file", test_file)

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

rolldown_test_rule = rule(
    impl = _rolldown_test_impl,
    attrs = {
        "target": attrs.dep(),
        "test_files": attrs.list(attrs.source(), default = []),
        "env": attrs.option(attrs.string(), default = None),
        "screenshot": attrs.bool(default = False),
        "watch": attrs.bool(default = False),
        "_runner_bin": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_bin"),
    },
)

def _rolldown_dev_impl(ctx):
    runner = ctx.attrs._runner_bin[DefaultInfo].default_outputs[0]
    bundle = ctx.attrs.target[RolldownBundleInfo]
    cmd = cmd_args([
        runner,
        "dev",
        "--target",
        str(ctx.label),
        "--bundle",
        bundle.mjs,
        "--html",
        bundle.html,
        "--port",
        str(ctx.attrs.port),
        "--watch",
        "true" if ctx.attrs.watch else "false",
    ])
    return [
        DefaultInfo(default_output = bundle.mjs, other_outputs = [bundle.html]),
        RunInfo(args = cmd),
    ]

rolldown_dev_rule = rule(
    impl = _rolldown_dev_impl,
    attrs = {
        "target": attrs.dep(providers = [RolldownBundleInfo]),
        "port": attrs.int(default = 4173),
        "watch": attrs.bool(default = False),
        "_runner_bin": attrs.dep(default = "//crates/rolldown_runner:rolldown_runner_bin"),
    },
)
