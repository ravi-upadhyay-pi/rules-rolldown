"""The Buck2 `rolldown_lib` rule."""

load("//buck2:cli.bzl", "cli_attr")
load("//buck2:providers.bzl", "LibrarySet", "RolldownInfo", "label_id", "owned_path")
load(
    "//starlark:core.bzl",
    "MODES",
    "PLATFORMS",
    "bind_plugin_inputs",
    "compile_spec",
    "library_spec",
    "lower_plugins",
    "surface",
)

PLUGIN_ATTRS = {
    "plugins": attrs.string(default = "[]"),
    "plugin_inputs": attrs.list(attrs.source(), default = []),
    "plugin_input_keys": attrs.list(attrs.string(), default = []),
}

def plugin_kwargs(plugins):
    """Attributes for `PLUGIN_ATTRS`."""
    lowered = lower_plugins(plugins)
    return {
        "plugins": json.encode(lowered.uses),
        "plugin_inputs": lowered.input_labels,
        "plugin_input_keys": lowered.input_keys,
    }

def bound_plugins(ctx):
    """Plugin uses with their input files filled in."""
    return bind_plugin_inputs(
        json.decode(ctx.attrs.plugins),
        ctx.attrs.plugin_input_keys,
        ctx.attrs.plugin_inputs,
    )

def library_info(ctx, spec, deps, compiled = {}):
    """Provider for a library, given its spec and `{mode: compiled directory}`."""
    return RolldownInfo(
        id = spec["id"],
        name = spec["name"],
        surface = surface(spec),
        libraries = ctx.actions.tset(
            LibrarySet,
            value = struct(spec = spec, compiled = compiled),
            children = [dep[RolldownInfo].libraries for dep in deps],
        ),
    )

def _rolldown_lib_impl(ctx):
    side_effects = ctx.attrs.side_effects
    spec = library_spec(
        id = label_id(ctx.label),
        name = ctx.attrs.module_name,
        srcs = {owned_path(ctx, source): source for source in ctx.attrs.srcs},
        exports = {
            subpath: owned_path(ctx, source)
            for subpath, source in ctx.attrs.exports.items()
        },
        deps = [dep[RolldownInfo] for dep in ctx.attrs.deps],
        define = ctx.attrs.define,
        tsconfig = json.decode(ctx.attrs.tsconfig),
        module_types = ctx.attrs.module_types,
        side_effects = None if side_effects == None else [
            owned_path(ctx, source)
            for source in side_effects
        ],
        platforms = ctx.attrs.platforms,
        plugins = bound_plugins(ctx),
        bundle_imports = ctx.attrs.bundle_imports,
        keep_deps = [dep[RolldownInfo].id for dep in ctx.attrs.keep_deps],
    )
    compiled = _compile(ctx, spec) if ctx.attrs.prebundle else {}
    return [
        DefaultInfo(default_outputs = compiled.values() or ctx.attrs.srcs),
        ValidationInfo(validations = [
            ValidationSpec(name = "imports", validation_result = _check(ctx, spec)),
        ]),
        library_info(ctx, spec, ctx.attrs.deps, compiled),
    ]

def _check(ctx, spec):
    """Checks imports against the deps' names and exports; their files are not inputs."""
    check = {"library": spec, "deps": [dep[RolldownInfo].surface for dep in ctx.attrs.deps]}
    result = ctx.actions.declare_output("checked.json")
    ctx.actions.run(
        cmd_args(
            ctx.attrs.cli[RunInfo],
            "check",
            "--spec",
            ctx.actions.write_json("check.json", check, with_inputs = True),
            "--out",
            result.as_output(),
        ),
        category = "rolldown_check",
    )
    return result

def _compile(ctx, spec):
    """Declares one action per mode; a build only runs the ones it needs."""
    spec_file = ctx.actions.write_json("compile.json", compile_spec(spec), with_inputs = True)
    compiled = {}
    for mode in MODES:
        out = ctx.actions.declare_output(mode, dir = True)
        ctx.actions.run(
            cmd_args(
                ctx.attrs.cli[RunInfo],
                "compile",
                "--spec",
                spec_file,
                "--mode",
                mode,
                "--out",
                out.as_output(),
            ),
            category = "rolldown_compile",
            identifier = mode,
        )
        compiled[mode] = out
    return compiled

_rolldown_lib = rule(
    impl = _rolldown_lib_impl,
    attrs = PLUGIN_ATTRS | {
        "srcs": attrs.list(attrs.source()),
        "deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "keep_deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "module_name": attrs.string(default = ""),
        "exports": attrs.dict(attrs.string(), attrs.source(), default = {}),
        "prebundle": attrs.bool(default = False),
        "define": attrs.dict(attrs.string(), attrs.string(), default = {}),
        "tsconfig": attrs.string(default = "{}"),
        "module_types": attrs.dict(attrs.string(), attrs.string(), default = {}),
        "side_effects": attrs.option(attrs.list(attrs.source()), default = None),
        "platforms": attrs.list(attrs.string(), default = PLATFORMS),
        "bundle_imports": attrs.list(attrs.string(), default = []),
        "cli": cli_attr(),
    },
)

def rolldown_lib(name, srcs, plugins = [], tsconfig = {}, **kwargs):
    """Same arguments as the Bazel rule of this name."""
    _rolldown_lib(
        name = name,
        srcs = srcs,
        tsconfig = json.encode(tsconfig),
        **(plugin_kwargs(plugins) | kwargs)
    )
