"""The Buck2 `rolldown_lib` rule."""

load("//buck2:providers.bzl", "LibrarySet", "RolldownInfo", "TsConfigInfo", "label_id", "owned_path", "unique_artifact_map")
load("//buck2:toolchain.bzl", "RolldownToolchainInfo", "rolldown_toolchain_dep")
load(
    "//starlark:core.bzl",
    "MODES",
    "PLATFORMS",
    "bind_plugin_inputs",
    "check_options",
    "check_spec",
    "compile_spec",
    "emit_options",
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

# Attributes of rules that type-check their sources.
TYPECHECK_ATTRS = {
    "tsconfig": attrs.option(attrs.dep(providers = [TsConfigInfo]), default = None),
    "typecheck": attrs.option(attrs.bool(), default = None),
    "types": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
}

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

def tsconfig_options(ctx):
    """Options of the rule's own `tsconfig`, or else of the toolchain's default."""
    if ctx.attrs.tsconfig:
        return ctx.attrs.tsconfig[TsConfigInfo].options
    default = ctx.attrs._toolchain[RolldownToolchainInfo].default_tsconfig
    return default.options if default else {}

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

def library_source_paths(owner, field, srcs, pairs):
    """Checks that each `(path, source)` matches the exact artifact in `srcs`, returning `(paths, error)`."""
    paths = []
    for path, source in pairs:
        if path not in srcs:
            return None, "%s: `%s` lists %r, which is not in `srcs`" % (owner, field, path)
        if srcs[path] != source:
            return None, "%s: `%s` artifact for %r does not match the artifact in `srcs`" % (owner, field, path)
        paths.append(path)
    return paths, None

def _rolldown_lib_impl(ctx):
    side_effects = ctx.attrs.side_effects
    tsconfig = tsconfig_options(ctx)
    owner = label_id(ctx.label)
    srcs, error = unique_artifact_map(
        owner,
        "srcs",
        [(owned_path(ctx, source), source) for source in ctx.attrs.srcs],
    )
    if error:
        fail(error)
    export_items = ctx.attrs.exports.items()
    export_paths, error = library_source_paths(
        owner,
        "exports",
        srcs,
        [(owned_path(ctx, source), source) for _, source in export_items],
    )
    if error:
        fail(error)
    side_effect_paths = None
    if side_effects != None:
        side_effect_paths, error = library_source_paths(
            owner,
            "side_effects",
            srcs,
            [(owned_path(ctx, source), source) for source in side_effects],
        )
        if error:
            fail(error)
    spec = library_spec(
        id = owner,
        name = ctx.attrs.module_name,
        srcs = srcs,
        exports = {subpath: export_paths[index] for index, (subpath, _) in enumerate(export_items)},
        deps = [dep[RolldownInfo] for dep in ctx.attrs.deps],
        types = [package[RolldownInfo] for package in ctx.attrs.types],
        define = ctx.attrs.define,
        tsconfig = emit_options(tsconfig),
        module_types = ctx.attrs.module_types,
        side_effects = side_effect_paths,
        platforms = ctx.attrs.platforms,
        plugins = bound_plugins(ctx),
        bundle_imports = ctx.attrs.bundle_imports,
        keep_deps = [dep[RolldownInfo].id for dep in ctx.attrs.keep_deps],
    )
    compiled = _compile(ctx, spec) if ctx.attrs.prebundle else {}
    info = library_info(ctx, spec, ctx.attrs.deps, compiled, types = ctx.attrs.types)
    # Validation actions run when a library is built without blocking downstream compilation.
    validations = [ValidationSpec(name = "imports", validation_result = _check(ctx, spec))]
    validations += typecheck_validations(ctx, info, tsconfig, ctx.attrs.platforms)
    return [
        DefaultInfo(default_outputs = compiled.values() or ctx.attrs.srcs),
        ValidationInfo(validations = validations),
        info,
    ]

def unique_surfaces(pairs):
    """Deduplicates `(id, surface)` pairs by canonical `RolldownInfo.id` (for alias labels)."""
    return {id: surface for id, surface in pairs}.values()

def _check(ctx, spec):
    """Checks imports against the deps' names and exports; their files are not inputs."""
    surfaces = unique_surfaces([(dep[RolldownInfo].id, dep[RolldownInfo].surface) for dep in ctx.attrs.deps])
    check = check_spec(spec, surfaces)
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

def typecheck_validations(ctx, info, tsconfig, platforms, associates = []):
    """Validation of the library's types, unless the rule or the toolchain turned it off.

    Unlike the import check, this reads dependencies, because types come from their code.
    """
    toolchain = ctx.attrs._toolchain[RolldownToolchainInfo]
    enabled = toolchain.default_typecheck if ctx.attrs.typecheck == None else ctx.attrs.typecheck
    if not enabled:
        return []
    spec = typecheck_spec(
        library = info.id,
        libraries = [library.spec for library in info.typed_libraries.traverse()],
        options = check_options(tsconfig, platforms),
        associates = associates,
    )
    result = ctx.actions.declare_output("typechecked.json", has_content_based_path = True)
    ctx.actions.run(
        cmd_args(
            toolchain.typechecker,
            "--spec",
            # `with_inputs = True` binds every source artifact and npm package directory named in
            # `spec` as action inputs so Buck2 materializes them and hashes them into the cache key.
            ctx.actions.write_json("typecheck.json", spec, with_inputs = True),
            "--out",
            result.as_output(),
        ),
        category = "rolldown_typecheck",
    )
    return [ValidationSpec(name = "types", validation_result = result)]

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
    attrs = PLUGIN_ATTRS | TYPECHECK_ATTRS | {
        "srcs": attrs.list(attrs.source()),
        "deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "keep_deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "module_name": attrs.string(default = ""),
        "exports": attrs.dict(attrs.string(), attrs.source(), default = {}),
        "prebundle": attrs.bool(default = False),
        "define": attrs.dict(attrs.string(), attrs.string(), default = {}),
        "module_types": attrs.dict(attrs.string(), attrs.string(), default = {}),
        "side_effects": attrs.option(attrs.list(attrs.source()), default = None),
        "platforms": attrs.list(attrs.string(), default = PLATFORMS),
        "bundle_imports": attrs.list(attrs.string(), default = []),
        "_toolchain": rolldown_toolchain_dep(),
    },
)

def rolldown_lib(name, srcs, plugins = [], **kwargs):
    """Declares TypeScript, JavaScript, CSS, and assets that are imported together.

    Args:
      name: Target name.
      srcs: Every file the library owns, including stylesheets and assets.
      plugins: `plugin(...)` uses that change this library's own files.
      **kwargs: `tsconfig` (a `tsconfig` target) and `typecheck` (whether type errors fail the
        build), which default to the toolchain's, `deps`, `types` (packages that only provide
        types, such as `@types/react`),
        `keep_deps` (deps that may be unused), `module_name` (bare import name),
        `exports` (subpath to file; all files are public without it), `prebundle` (compile and
        cache this library on its own), `define`, `module_types` (extension to `code`, `css`,
        `json`, `text`, `dataurl`, or `url`), `side_effects` (files that must run when imported;
        by default each module is analyzed), `platforms` (`browser`, `node`, or `neutral`; all by
        default), `bundle_imports` (specifiers that the
        bundle's plugins provide), and common attributes.
    """
    _rolldown_lib(
        name = name,
        srcs = srcs,
        **(plugin_kwargs(plugins) | kwargs)
    )
