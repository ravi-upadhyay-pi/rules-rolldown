load(
    ":rules.bzl",
    "npm_source_rule",
    "oxc_plugin_rule",
    "rolldown_bundle_rule",
    "rolldown_dev_rule",
    "rolldown_lib_rule",
    "rolldown_test_rule",
)

def oxc_plugin(name, crate_name, plugin_struct, entry, srcs = [], visibility = ["PUBLIC"]):
    oxc_plugin_rule(
        name = name,
        crate_name = crate_name,
        plugin_struct = plugin_struct,
        entry = entry,
        srcs = srcs,
        visibility = visibility,
    )

def rolldown_lib(
        name,
        srcs = [],
        deps = [],
        plugins = [],
        prebundle = False,
        package_name = None,
        mode = "dev",
        tests = [],
        screenshot_tests = [],
        visibility = ["PUBLIC"]):
    rolldown_lib_rule(
        name = name,
        srcs = srcs,
        deps = deps,
        plugins = plugins,
        prebundle = prebundle,
        package_name = package_name,
        mode = mode,
        visibility = visibility,
    )

    # Generated _test and _test_watch targets (happy-dom by default).
    rolldown_test_rule(
        name = "{}_test".format(name),
        target = ":{}".format(name),
        test_files = tests,
        env = "happy-dom",
        screenshot = False,
        watch = False,
        visibility = visibility,
    )
    rolldown_test_rule(
        name = "{}_test_watch".format(name),
        target = ":{}".format(name),
        test_files = tests,
        env = "happy-dom",
        screenshot = False,
        watch = True,
        visibility = visibility,
    )

    # Browser test targets are only emitted when screenshot tests exist.
    if screenshot_tests:
        rolldown_test_rule(
            name = "{}_screenshot_test".format(name),
            target = ":{}".format(name),
            test_files = screenshot_tests,
            env = "browser",
            screenshot = True,
            watch = False,
            visibility = visibility,
        )
        rolldown_test_rule(
            name = "{}_screenshot_test_watch".format(name),
            target = ":{}".format(name),
            test_files = screenshot_tests,
            env = "browser",
            screenshot = True,
            watch = True,
            visibility = visibility,
        )

def rolldown_npm_lib(
        name,
        package,
        version,
        source_file = None,
        registry = "https://registry.npmjs.org",
        deps = [],
        plugins = [],
        mode = "prod",
        visibility = ["PUBLIC"]):
    src_target = "{}_npm_src".format(name)
    npm_source_rule(
        name = src_target,
        package = package,
        version = version,
        registry = registry,
        source_file = source_file,
        visibility = visibility,
    )
    rolldown_lib(
        name = name,
        srcs = [":{}".format(src_target)],
        deps = deps,
        plugins = plugins,
        prebundle = True,
        package_name = package,
        mode = mode,
        visibility = visibility,
    )

def rolldown_bundle(
        name,
        entry,
        deps = [],
        plugins = [],
        mode = "prod",
        minify = False,
        tests = [],
        screenshot_tests = [],
        port = 4173,
        visibility = ["PUBLIC"]):
    # Intentionally does NOT accept `srcs`; only rolldown_lib targets in `deps`.
    rolldown_bundle_rule(
        name = name,
        entry = entry,
        deps = deps,
        plugins = plugins,
        mode = mode,
        minify = minify,
        visibility = visibility,
    )

    rolldown_test_rule(
        name = "{}_test".format(name),
        target = ":{}".format(name),
        test_files = tests,
        env = "happy-dom",
        screenshot = False,
        watch = False,
        visibility = visibility,
    )
    rolldown_test_rule(
        name = "{}_test_watch".format(name),
        target = ":{}".format(name),
        test_files = tests,
        env = "happy-dom",
        screenshot = False,
        watch = True,
        visibility = visibility,
    )

    if screenshot_tests:
        rolldown_test_rule(
            name = "{}_screenshot_test".format(name),
            target = ":{}".format(name),
            test_files = screenshot_tests,
            env = "browser",
            screenshot = True,
            watch = False,
            visibility = visibility,
        )
        rolldown_test_rule(
            name = "{}_screenshot_test_watch".format(name),
            target = ":{}".format(name),
            test_files = screenshot_tests,
            env = "browser",
            screenshot = True,
            watch = True,
            visibility = visibility,
        )

    rolldown_dev_rule(
        name = "{}_dev".format(name),
        target = ":{}".format(name),
        port = port,
        watch = False,
        visibility = visibility,
    )
    rolldown_dev_rule(
        name = "{}_dev_watch".format(name),
        target = ":{}".format(name),
        port = port,
        watch = True,
        visibility = visibility,
    )
