"""The Weld `rolldown_bundle` and `rolldown_test` rules."""

load("//starlark:core.bzl", "bundle_spec", "emit_options", "library_spec", "plugins_error", "prebundled_spec", "test_entries", "test_platform")
load("//starlark:output.bzl", "dev_plugins", "entry_outputs", "output_error", "output_fields", "static_files_error")
load(
    "//rules:library.bzl",
    "TYPECHECK_ATTRS",
    "imports_validation",
    "library_info",
    "merge_runtime_deps",
    "tsconfig_options",
    "typecheck_validations",
)
load("//rules:plugin.bzl", "PLUGIN_ATTRS", "has_custom_plugins", "plugin_infos", "plugin_uses", "select_runner")
load("//rules:providers.bzl", "LibrarySet", "RolldownInfo", "label_id", "owned_path", "unique_artifact_map")
load("//rules:toolchain.bzl", "DEFAULT_PATH", "RolldownToolchainInfo", "node_action_env", "rolldown_toolchain_dep")

_BUNDLE_OPTIONS = ["url_assets", "lazy_barrel", "fail_on_warnings", "single_file", "stable_stylesheets", "strict_execution_order"]

_TYPED_OPTIONS = {
    "minify": "minify_options",
    "code_splitting": "code_splitting",
    "filenames": "filenames",
}

def encode_bundle_options(owner, kwargs):
    """Replaces typed option structs with JSON, rejecting raw strings and wrong types."""
    encoded = dict(kwargs)
    for name, kind in _TYPED_OPTIONS.items():
        if name not in kwargs or kwargs[name] == None:
            continue
        value = kwargs[name]
        if name == "minify" and type(value) == "bool":
            continue
        if type(value) != "struct":
            expected = "a bool or `%s(...)`" % kind if name == "minify" else "`%s(...)`" % kind
            return None, "%s: `%s` must be %s, got %s" % (owner, name, expected, type(value))
        encoded[name] = json.encode(value)
    return encoded, None

def _decode_options(value):
    return json.decode(value) if type(value) == "string" else value

def _output_options(ctx):
    """The bundle's output options as plain values, after checking that they fit together."""
    options = {
        "code_splitting": _decode_options(ctx.attrs.code_splitting),
        "entries": ctx.attrs.entries.keys(),
        "entry_exports": ctx.attrs.entry_exports,
        "filenames": _decode_options(ctx.attrs.filenames),
        "format": ctx.attrs.format,
        "keep_names": ctx.attrs.keep_names,
        "minify": _decode_options(ctx.attrs.minify),
        "mode": ctx.attrs.mode,
        "platform": ctx.attrs.platform,
        "single_file": ctx.attrs.single_file,
        "sourcemap": ctx.attrs.sourcemap,
        "static_files": ctx.attrs.static_files,
    }
    error = output_error(**options)
    if error:
        fail("%s: %s" % (label_id(ctx.label), error))
    return options

def _link(ctx, infos, mode, raw, plugins):
    """Specs of every library in a link, using compiled ones unless `raw`, and the runner for it.

    The link compiles raw libraries, so the runner also needs their plugins.
    """
    roots = ctx.actions.tset(LibrarySet, children = [info.libraries for info in infos])
    libraries = []
    needs_custom = has_custom_plugins(plugins)
    for library in roots.traverse(ordering = "postorder"):
        if library.compiled and not raw:
            libraries.append(prebundled_spec(library.spec, library.compiled[mode]))
        else:
            libraries.append(library.spec)
            needs_custom = needs_custom or library.has_custom_plugins
    return struct(libraries = libraries, runner = select_runner(ctx, needs_custom))

def _run_bundle(ctx, runner, spec):
    out = ctx.actions.declare_output("dist", dir = True)
    ctx.actions.run(
        cmd_args(
            runner,
            "bundle",
            "--spec",
            ctx.actions.write_json("bundle.json", spec, with_inputs = True),
            "--out",
            out.as_output(),
        ),
        env = node_action_env(ctx),
        category = "rolldown_bundle",
    )
    return out

def _bundle(ctx, raw, dev = False):
    """The spec of a bundle, the runner that links it, and where to serve it from if `dev`."""
    infos = {name: dep[RolldownInfo] for name, dep in ctx.attrs.entries.items()}
    options = _output_options(ctx)
    plugins = plugin_infos(ctx)
    link = _link(ctx, infos.values(), ctx.attrs.mode, raw, plugins)
    uses = plugin_uses(ctx, "bundle", plugins)
    base = None
    if dev:
        uses, base = dev_plugins(uses, label_id(ctx.label), ctx.attrs.static_files)
    spec = bundle_spec(
        label = label_id(ctx.label),
        entries = {name: struct(library = info.id, path = None) for name, info in infos.items()},
        libraries = link.libraries,
        platform = ctx.attrs.platform,
        mode = ctx.attrs.mode,
        format = ctx.attrs.format,
        target = ctx.attrs.target,
        define = ctx.attrs.define,
        plugins = uses,
        output = output_fields(**options),
        static_files = ctx.attrs.static_files,
        **{name: getattr(ctx.attrs, name) for name in _BUNDLE_OPTIONS}
    )
    outputs = entry_outputs(
        format = options["format"],
        entries = options["entries"],
        filenames = options["filenames"],
        sourcemap = options["sourcemap"],
        stable_stylesheets = ctx.attrs.stable_stylesheets,
        pages = [page for plugin in plugins if plugin.builtin for page in plugin.options.get("pages", {})],
    )
    return struct(runner = link.runner, spec = spec, outputs = outputs, base = base)

def _rolldown_bundle_impl(ctx):
    bundle = _bundle(ctx, ctx.attrs.force_raw)
    out = _run_bundle(ctx, bundle.runner, bundle.spec)
    return [DefaultInfo(
        default_output = out,
        sub_targets = {path: [DefaultInfo(default_output = out.project(path))] for path in bundle.outputs},
    )]

def _rolldown_dev_impl(ctx):
    bundle = _bundle(ctx, ctx.attrs.force_raw, dev = True)
    out = _run_bundle(ctx, bundle.runner, bundle.spec)
    return [
        DefaultInfo(default_output = out),
        RunInfo(args = cmd_args(bundle.runner, "serve", "--bundle", out, "--base", bundle.base)),
    ]

def _watched_spec(ctx, spec):
    """Writes `spec` for a program that watches it. Building the target updates a running one."""
    file = ctx.actions.write_json("watched.json", spec, with_inputs = True)
    return DefaultInfo(default_output = file), file

def _rolldown_dev_watch_impl(ctx):
    bundle = _bundle(ctx, raw = True, dev = True)
    default_info, spec_file = _watched_spec(ctx, bundle.spec)
    command = cmd_args(bundle.runner, "dev", "--spec", spec_file, "--base", bundle.base)
    return [default_info, RunInfo(args = command)]

_ATTRS = PLUGIN_ATTRS | {
    "entries": attrs.dict(attrs.string(), attrs.dep(providers = [RolldownInfo])),
    "platform": attrs.string(default = "browser"),
    "format": attrs.string(default = "esm"),
    "target": attrs.string(default = ""),
    "define": attrs.dict(attrs.string(), attrs.string(), default = {}),
    "minify": attrs.option(attrs.one_of(attrs.bool(), attrs.string()), default = None),
    "sourcemap": attrs.one_of(attrs.bool(), attrs.string(), default = False),
    "code_splitting": attrs.option(attrs.string(), default = None),
    "filenames": attrs.option(attrs.string(), default = None),
    "keep_names": attrs.option(attrs.bool(), default = None),
    "entry_exports": attrs.option(attrs.bool(), default = None),
    "url_assets": attrs.bool(default = False),
    "lazy_barrel": attrs.bool(default = False),
    "fail_on_warnings": attrs.bool(default = False),
    "stable_stylesheets": attrs.bool(default = False),
    "single_file": attrs.bool(default = False),
    "mode": attrs.string(default = "production"),
    "force_raw": attrs.bool(default = False),
    "strict_execution_order": attrs.bool(default = False),
    "static_files": attrs.dict(attrs.string(), attrs.source(), default = {}),
    "_toolchain": rolldown_toolchain_dep(),
}

_rolldown_bundle = rule(impl = _rolldown_bundle_impl, attrs = _ATTRS)
_rolldown_dev = rule(impl = _rolldown_dev_impl, attrs = _ATTRS)
_rolldown_dev_watch = rule(impl = _rolldown_dev_watch_impl, attrs = _ATTRS)

def _force_raw():
    """`-c rolldown.force_raw=true` links every library from sources."""
    return read_config("rolldown", "force_raw", "false") == "true"

def _entries(name, entry, entries):
    if (entry == None) == (not entries):
        fail("%s: set exactly one of `entry` and `entries`" % name)
    return entries or {name: entry}

def rolldown_bundle(name, entry = None, entries = {}, force_raw = False, **kwargs):
    """Links libraries into a directory.

    Files with known paths are also targets, such as `:app[app.mjs]`.

    A bundle for browsers also has two targets for `weld run`, which serve it in development mode:
    `:app_dev` serves what was built, and `:app_dev_watch` links again after every edit. Neither
    exists with `format = "cjs"`.

    Args:
      name: Target name, and the output name of `entry`.
      entry: `rolldown_lib` whose `.` export starts the bundle.
      entries: Output name to `rolldown_lib`, for several entries.
      force_raw: Whether to ignore precompiled libraries.
      **kwargs: `plugins` (`rolldown_plugin` targets that shape the output), `runner` (a
        `rolldown_runner` to use instead of the toolchain's; it also needs the plugins of libraries
        without `prebundle`), `platform` (`browser`, `node`, or `neutral`), `mode` (`production` or
        `development`), `format` (`esm`, `cjs`, `iife`), `target` (such as `es2020`), `define`,
        `minify` (a bool, or `minify_options(...)`; by default only in production, where `False`
        still removes unreachable code), `sourcemap` (a bool, `file` like `True`, `inline`, or
        `hidden` for maps that the code does not link to), `single_file` (inline dynamic imports), `code_splitting`
        (`code_splitting(...)`), `filenames` (`filenames(...)`), `keep_names` (whether functions
        and classes keep their `name`; by default on Node), `entry_exports` (whether entries keep
        exports that the bundle does not use; by default except in browsers), `url_assets` (copy
        files in `new URL("…", import.meta.url)`), `lazy_barrel` (skip unused parts of modules that
        only export from others), `fail_on_warnings`, `stable_stylesheets` (write
        an empty stylesheet for entries without styles, so that `:app[app.css]` always exists),
        `strict_execution_order`, `static_files`
        (output path to file or directory), and common attributes.
    """
    kwargs, error = encode_bundle_options(name, kwargs)
    if error:
        fail(error)
    kwargs |= {
        "entries": _entries(name, entry, entries),
        "force_raw": force_raw or _force_raw(),
    }
    _rolldown_bundle(name = name, **kwargs)
    if kwargs.get("platform", "browser") == "browser" and kwargs.get("format") != "cjs":
        kwargs |= {"mode": "development", "minify": None, "sourcemap": True}
        _rolldown_dev(name = name + "_dev", **kwargs)
        _rolldown_dev_watch(name = name + "_dev_watch", **kwargs)

def _test(ctx, raw):
    """The spec of a test's bundle, the runner for it, the options to run it, and its validations."""
    id = label_id(ctx.label)
    platform = test_platform(id, ctx.attrs.env, ctx.attrs.screenshot)
    plugins = plugin_infos(ctx)
    error = plugins_error(None, plugins) or static_files_error(ctx.attrs.static_files)
    if error:
        fail("%s: %s" % (id, error))
    library_plugins = plugin_infos(ctx, scopes = ["lib", "both"])
    bundle_plugins = plugin_infos(ctx, scopes = ["bundle", "both"])
    deps = merge_runtime_deps(ctx.attrs.deps + ctx.attrs.associates, library_plugins)
    dep_infos = [dep.rolldown for dep in deps]
    own_deps = [dep.label for dep in ctx.attrs.deps]
    srcs, error = unique_artifact_map(
        id,
        "srcs",
        [(owned_path(ctx, source), source) for source in ctx.attrs.srcs],
    )
    if error:
        fail(error)
    tsconfig = tsconfig_options(ctx, library_plugins)
    allow_node_builtins = ctx.attrs.env != "browser"
    library = library_spec(
        id = id,
        name = "",
        srcs = srcs,
        exports = {},
        deps = dep_infos,
        types = [package[RolldownInfo] for package in ctx.attrs.types],
        define = {},
        tsconfig = emit_options(tsconfig),
        module_types = {},
        side_effects = None,
        platforms = [platform],
        # A plugin with both scopes may be there only for its bundle side.
        plugins = plugin_uses(ctx, "lib", library_plugins, may_match_nothing = ["both"]),
        bundle_imports = [
            module
            for plugin in bundle_plugins
            for module in plugin.virtual_modules
        ],
        # Whether a test needs private files of its associates is up to it.
        keep_deps = [dep.rolldown.id for dep in deps if dep.label not in own_deps],
    )
    entries = {name: struct(library = id, path = path) for name, path in test_entries(srcs).items()}
    if not entries:
        fail("%s: no file in `srcs` is called `*.test.*`" % id)
    info = library_info(ctx, library, dep_infos, library_plugins, types = [package[RolldownInfo] for package in ctx.attrs.types])
    associates = [associate[RolldownInfo].id for associate in ctx.attrs.associates]
    link = _link(ctx, [info], ctx.attrs.mode, raw, plugins)
    spec = bundle_spec(
        label = id,
        entries = entries,
        libraries = link.libraries,
        platform = platform,
        mode = ctx.attrs.mode,
        plugins = plugin_uses(ctx, "bundle", bundle_plugins),
        output = output_fields(
            mode = ctx.attrs.mode,
            platform = platform,
            minify = False,
            sourcemap = True,
            code_splitting = None,
            filenames = None,
            keep_names = None,
            entry_exports = None,
        ),
        static_files = ctx.attrs.static_files,
        associates = associates,
        allow_node_builtins = allow_node_builtins,
        omit_css = ctx.attrs.omit_css,
    )
    toolchain = ctx.attrs._toolchain[RolldownToolchainInfo]
    options = cmd_args("--env", ctx.attrs.env)
    # Only attach `--node` for Node-backed test environments so browser tests and non-test
    # builds never download or materialize a hermetic Node.js binary.
    if ctx.attrs.env != "browser":
        options.add("--node", toolchain.node)
    else:
        browser = read_root_config("rolldown", "browser", "")
        if browser:
            options.add("--browser", browser)
    if ctx.attrs.env == "happy-dom":
        dom = ctx.attrs._dom[DefaultInfo].default_outputs[0]
        options.add("--dom", cmd_args(dom, format = "{}/happy_dom.mjs"))
    if ctx.attrs.screenshot:
        options.add("--screenshot")
    validations = [ValidationSpec(
        name = "imports",
        validation_result = imports_validation(
            ctx,
            link.runner,
            library,
            dep_infos,
            associates = associates,
            allow_node_builtins = allow_node_builtins,
        ),
    )]
    for result in typecheck_validations(ctx, info, tsconfig, [platform], plugins, associates):
        validations.append(ValidationSpec(name = "typecheck", validation_result = result))
    test_env = {"PATH": DEFAULT_PATH} if (ctx.attrs.env == "browser" or type(toolchain.node) == "string") else {}
    return struct(
        runner = link.runner,
        spec = spec,
        entries = entries.keys(),
        options = options,
        test_env = test_env,
        validations = validations,
    )

def _rolldown_test_impl(ctx):
    test = _test(ctx, ctx.attrs.force_raw)
    bundle = _run_bundle(ctx, test.runner, test.spec)
    command = cmd_args(test.runner, "test", "--bundle", bundle, test.options, test.entries)
    return [
        DefaultInfo(default_output = bundle),
        ValidationInfo(validations = test.validations),
        RunInfo(args = command),
        TestInfo(
            name = ctx.label.name,
            command = command,
            env = test.test_env,
            run_from_project_root = True,
        ),
    ]

def _rolldown_test_watch_impl(ctx):
    test = _test(ctx, raw = True)
    default_info, spec_file = _watched_spec(ctx, test.spec)
    command = cmd_args(test.runner, "watch-tests", "--spec", spec_file, test.options)
    return [default_info, RunInfo(args = command)]

_TEST_ATTRS = PLUGIN_ATTRS | TYPECHECK_ATTRS | {
    "srcs": attrs.list(attrs.source()),
    "deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
    "associates": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
    "env": attrs.string(default = "happy-dom"),
    "omit_css": attrs.bool(default = False),
    "screenshot": attrs.bool(default = False),
    "static_files": attrs.dict(attrs.string(), attrs.source(), default = {}),
    "mode": attrs.string(default = "development"),
    "force_raw": attrs.bool(default = False),
    "_toolchain": rolldown_toolchain_dep(),
    "_dom": attrs.exec_dep(default = "@rules_rolldown//happy_dom:happy_dom"),
}

_rolldown_test = rule(impl = _rolldown_test_impl, attrs = _TEST_ATTRS, is_test = True)
_rolldown_test_watch = rule(impl = _rolldown_test_watch_impl, attrs = _TEST_ATTRS)

def rolldown_test(name, srcs, force_raw = False, **kwargs):
    """Runs each `*.test.*` file in `srcs` after linking them into a test bundle.

    A test fails if it throws, or if nothing handles an error or a rejected promise. Files are run by
    their names, such as `button.test` for `ui/button.test.tsx`. Imports and types are checked like
    those of a library.

    Each of `plugins` applies to the test's own `srcs`, to the bundle, or to both, according to its
    `scope`. `runner`, `tsconfig`, `typecheck`, and `types` work as in `rolldown_lib`.
    `omit_css` leaves out stylesheets, for tests that do not look at styles.

    `weld run :ui_test_watch` runs the tests of `:ui_test` again after every edit. It does not check
    imports and types.
    """
    kwargs |= {"srcs": srcs, "force_raw": force_raw or _force_raw()}
    _rolldown_test(name = name, **kwargs)
    _rolldown_test_watch(name = name + "_watch", **kwargs)
