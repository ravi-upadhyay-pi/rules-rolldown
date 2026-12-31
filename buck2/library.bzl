"""The Buck2 `rolldown_lib` rule."""

load("//buck2:providers.bzl", "LibrarySet", "RolldownInfo", "label_id", "owned_path")
load("//buck2:toolchain.bzl", "RolldownToolchainInfo", "rolldown_toolchain_dep")
load(
    "//starlark:core.bzl",
    "MODES",
    "PLATFORMS",
    "bind_plugin_inputs",
    "check_spec",
    "compile_spec",
    "library_spec",
    "lower_plugins",
    "surface",
    "typecheck_spec",
)

PLUGIN_ATTRS = {
    "plugins": attrs.string(default = "[]"),
    "plugin_inputs": attrs.list(attrs.source(), default = []),
    "plugin_input_keys": attrs.list(attrs.string(), default = []),
}

# Parallel attribute set (`bundle_plugins`, `bundle_plugin_inputs`, `bundle_plugin_input_keys`)
# for rules like `rolldown_test` that compile own sources and also link a bundle.
BUNDLE_PLUGIN_ATTRS = {"bundle_" + name: value for name, value in PLUGIN_ATTRS.items()}

def plugin_kwargs(plugins, prefix = ""):
    """Attributes for `PLUGIN_ATTRS`, or for `BUNDLE_PLUGIN_ATTRS` with the prefix `bundle_`."""
    lowered = lower_plugins(plugins)
    return {
        prefix + "plugins": json.encode(lowered.uses),
        prefix + "plugin_inputs": lowered.input_labels,
        prefix + "plugin_input_keys": lowered.input_keys,
    }

def bound_plugins(ctx, prefix = ""):
    """Plugin uses with their input file artifacts filled in.

    Pass `prefix = "bundle_"` on rules that separate source-level and bundle-level plugins.
    """
    return bind_plugin_inputs(
        json.decode(getattr(ctx.attrs, prefix + "plugins")),
        getattr(ctx.attrs, prefix + "plugin_input_keys"),
        getattr(ctx.attrs, prefix + "plugin_inputs"),
    )

def _lower_typecheck(typecheck):
    """JSON of the `compilerOptions` in `typecheck`, or an empty string for `False`."""
    if isinstance(typecheck, bool):
        return "{}" if typecheck else ""
    return json.encode(typecheck)

def library_info(ctx, spec, deps, compiled = {}, types = []):
    """Provider for a library, given its spec and `{mode: compiled directory}`."""
    library = struct(spec = spec, compiled = compiled)
    return RolldownInfo(
        id = spec["id"],
        name = spec["name"],
        surface = surface(spec),
        libraries = ctx.actions.tset(
            LibrarySet,
            value = library,
            children = [dep[RolldownInfo].libraries for dep in deps],
        ),
        typed_libraries = ctx.actions.tset(
            LibrarySet,
            value = library,
            children = [dep[RolldownInfo].typed_libraries for dep in deps + types],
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
        types = [package[RolldownInfo] for package in ctx.attrs.types],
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
    info = library_info(ctx, spec, ctx.attrs.deps, compiled, types = ctx.attrs.types)
    # Validation actions run when a library is built without blocking downstream compilation.
    validations = [ValidationSpec(name = "imports", validation_result = _check(ctx, spec))]
    if ctx.attrs.typecheck:
        validations.append(ValidationSpec(name = "types", validation_result = _typecheck(ctx, info)))
    return [
        DefaultInfo(default_outputs = compiled.values() or ctx.attrs.srcs),
        ValidationInfo(validations = validations),
        info,
    ]

def _check(ctx, spec):
    """Checks imports against the deps' names and exports; their files are not inputs."""
    check = check_spec(spec, [dep[RolldownInfo].surface for dep in ctx.attrs.deps])
    result = ctx.actions.declare_output("checked.json", has_content_based_path = True)
    ctx.actions.run(
        cmd_args(
            ctx.attrs._toolchain[RolldownToolchainInfo].runner,
            "check",
            "--spec",
            ctx.actions.write_json("check.json", check, with_inputs = True),
            "--out",
            result.as_output(),
        ),
        category = "rolldown_check",
    )
    return result

def _typecheck(ctx, info):
    """Checks types. Unlike `_check`, this reads dependencies, because types come from their code."""
    spec = typecheck_spec(
        library = info.id,
        libraries = [library.spec for library in info.typed_libraries.traverse()],
        options = json.decode(ctx.attrs.typecheck),
    )
    result = ctx.actions.declare_output("typechecked.json", has_content_based_path = True)
    ctx.actions.run(
        cmd_args(
            ctx.attrs._toolchain[RolldownToolchainInfo].typechecker,
            "--spec",
            # `with_inputs = True` binds every source artifact and npm package directory named in
            # `spec` as action inputs so Buck2 materializes them and hashes them into the cache key.
            ctx.actions.write_json("typecheck.json", spec, with_inputs = True),
            "--out",
            result.as_output(),
        ),
        category = "rolldown_typecheck",
    )
    return result

def _compile(ctx, spec):
    """Declares one action per mode; a build only runs the ones it needs."""
    spec_file = ctx.actions.write_json("compile.json", compile_spec(spec), with_inputs = True)
    compiled = {}
    for mode in MODES:
        out = ctx.actions.declare_output(mode, dir = True, has_content_based_path = True)
        ctx.actions.run(
            cmd_args(
                ctx.attrs._toolchain[RolldownToolchainInfo].runner,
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
        "typecheck": attrs.string(default = ""),
        "types": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "_toolchain": rolldown_toolchain_dep(),
    },
)

def rolldown_lib(name, srcs, plugins = [], tsconfig = {}, typecheck = False, **kwargs):
    """Declares TypeScript, JavaScript, CSS, and assets that are imported together.

    Args:
      name: Target name.
      srcs: Every file the library owns, including stylesheets and assets.
      plugins: `plugin(...)` uses that change this library's own files.
      tsconfig: `jsxImportSource`, `jsxFactory`, `jsxFragmentFactory`, `experimentalDecorators`.
      typecheck: Whether to report type errors, or a dict of `compilerOptions` to check with.
      **kwargs: `deps`, `types` (packages that only provide types, such as `@types/react`),
        `keep_deps` (deps that may be unused), `module_name` (bare import name),
        `exports` (subpath to file; all files are public without it), `prebundle` (compile and
        cache this library on its own), `define`, `module_types` (extension to `code`, `css`,
        `json`, `text`, `dataurl`, or `url`), `side_effects` (files that must run when imported;
        by default each module is analyzed), `platforms`, `bundle_imports` (specifiers that the
        bundle's plugins provide), and common attributes.
    """
    _rolldown_lib(
        name = name,
        srcs = srcs,
        tsconfig = json.encode(tsconfig),
        typecheck = _lower_typecheck(typecheck),
        **(plugin_kwargs(plugins) | kwargs)
    )
