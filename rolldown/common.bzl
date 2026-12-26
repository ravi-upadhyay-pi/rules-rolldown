# Pure Starlark helpers for graph collection, externalization, plugin
# deduplication, and test environment policy.

def collect_lib_graph(dep_infos, self_plugins):
    """Collects transitive raw files, prebundled .mjs boundaries, externals, and plugins.

    prebundle = False libs act as transparent raw-file forwards (no build action).
    prebundle = True libs act as package.json-like boundaries whose package_name
    becomes external for downstream prebundle steps and deduplicated in bundles.
    """
    raw_srcs = []
    seen_raw = {}
    prebundled = []
    seen_pkgs = {}
    externals = []
    seen_ext = {}
    plugins = []
    seen_plugins = {}

    for info in dep_infos:
        for src in info.transitive_raw_srcs:
            key = src.short_path
            if key not in seen_raw:
                seen_raw[key] = True
                raw_srcs.append(src)

        for entry in info.transitive_prebundled:
            pkg = entry.package_name
            if pkg not in seen_pkgs:
                seen_pkgs[pkg] = True
                prebundled.append(entry)
            if pkg not in seen_ext:
                seen_ext[pkg] = True
                externals.append(pkg)

        for ext in info.externals:
            if ext not in seen_ext:
                seen_ext[ext] = True
                externals.append(ext)

        for plugin in info.plugins:
            if plugin.crate_name not in seen_plugins:
                seen_plugins[plugin.crate_name] = True
                plugins.append(plugin)

    for plugin in self_plugins:
        if plugin.crate_name not in seen_plugins:
            seen_plugins[plugin.crate_name] = True
            plugins.append(plugin)

    return struct(
        raw_srcs = raw_srcs,
        prebundled = prebundled,
        externals = externals,
        plugins = plugins,
    )

def resolve_test_env(screenshot, requested_env = None):
    """Enforces that browser tests are only enabled for screenshot-based tests."""
    if requested_env == "browser" and not screenshot:
        fail("Browser tests are only enabled for screenshot-based tests.")
    if screenshot:
        return "browser"
    return "happy-dom"

def plugin_registration_spec(plugin_info):
    return "{}::{}".format(plugin_info.crate_name, plugin_info.plugin_struct)
