"""The Weld `rolldown_lib` rule."""

load(
    "//starlark:core.bzl",
    "MODES",
    "PLATFORMS",
    "check_options",
    "check_spec",
    "compile_spec",
    "emit_options",
    "library_spec",
    "plugin_tsconfig",
    "surface",
    "typecheck_spec",
)
load("//rules:plugin.bzl", "PLUGIN_ATTRS", "has_custom_plugins", "plugin_infos", "plugin_uses", "select_runner")
load("//rules:providers.bzl", "LibrarySet", "NpmPackageInfo", "RolldownInfo", "TsConfigInfo", "label_id", "linkable", "owned_path", "unique_artifact_map")
load("//rules:toolchain.bzl", "RolldownToolchainInfo", "node_action_env", "rolldown_toolchain_dep")

# Attributes of rules that type-check their sources.
TYPECHECK_ATTRS = {
    "tsconfig": attrs.option(attrs.dep(providers = [TsConfigInfo]), default = None),
    "typecheck": attrs.option(attrs.bool(), default = None),
    "types": attrs.list(attrs.dep(providers = [NpmPackageInfo, RolldownInfo]), default = []),
}

def merge_runtime_deps(deps, plugins):
    """`deps` and plugin `runtime_deps` as `{label, rolldown}` structs, each target once."""
    runtime_deps = [dep for plugin in plugins for dep in plugin.runtime_deps]
    entries = [struct(label = dep.label, rolldown = dep[RolldownInfo]) for dep in deps] + runtime_deps
    return {entry.label: entry for entry in entries}.values()

def tsconfig_options(ctx, plugins):
    """Options of the rule's own `tsconfig`, or else of its plugins, or else of the toolchain."""
    if ctx.attrs.tsconfig:
        return ctx.attrs.tsconfig[TsConfigInfo].options
    provided, error = plugin_tsconfig(plugins)
    if error:
        fail("%s: %s" % (label_id(ctx.label), error))
    tsconfig = provided or ctx.attrs._toolchain[RolldownToolchainInfo].default_tsconfig
    return tsconfig.options if tsconfig else {}

def library_info(ctx, spec, deps, plugins = [], compiled = {}, types = []):
    """Provider for a library, given its spec, dependency `RolldownInfo`s, and `{mode: compiled directory}`."""
    library = linkable(spec, compiled, has_custom_plugins(plugins))
    return RolldownInfo(
        id = spec["id"],
        name = spec["name"],
        surface = surface(spec),
        libraries = ctx.actions.tset(
            LibrarySet,
            value = library,
            children = [dep.libraries for dep in deps],
        ),
        typed_libraries = ctx.actions.tset(
            LibrarySet,
            value = library,
            children = [dep.typed_libraries for dep in deps + types],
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
    plugins = plugin_infos(ctx)
    tsconfig = tsconfig_options(ctx, plugins)
    deps = merge_runtime_deps(ctx.attrs.deps, plugins)
    dep_infos = [dep.rolldown for dep in deps]
    # The plugin decides whether its packages are imported, but unused deps of the rule itself fail.
    own_deps = [dep.label for dep in ctx.attrs.deps]
    keep_deps = [dep[RolldownInfo].id for dep in ctx.attrs.keep_deps] + [dep.rolldown.id for dep in deps if dep.label not in own_deps]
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
        deps = dep_infos,
        types = [package[RolldownInfo] for package in ctx.attrs.types],
        define = ctx.attrs.define,
        tsconfig = emit_options(tsconfig),
        module_types = ctx.attrs.module_types,
        side_effects = side_effect_paths,
        platforms = ctx.attrs.platforms,
        plugins = plugin_uses(ctx, "lib", plugins),
        bundle_imports = ctx.attrs.bundle_imports,
        keep_deps = keep_deps,
    )
    runner = select_runner(ctx, has_custom_plugins(plugins))
    compiled = _compile(ctx, runner, spec) if ctx.attrs.prebundle else {}
    info = library_info(ctx, spec, dep_infos, plugins, compiled, types = [package[RolldownInfo] for package in ctx.attrs.types])
    # Validation actions run on build/test without blocking downstream compilation.
    validations = [ValidationSpec(name = "imports", validation_result = imports_validation(ctx, runner, spec, dep_infos))]
    for result in typecheck_validations(ctx, info, tsconfig, ctx.attrs.platforms, plugins):
        validations.append(ValidationSpec(name = "typecheck", validation_result = result))
    return [
        DefaultInfo(default_outputs = compiled.values() or ctx.attrs.srcs),
        ValidationInfo(validations = validations),
        info,
    ]

def unique_surfaces(pairs):
    """Deduplicates `(id, surface)` pairs by canonical `RolldownInfo.id` (for alias labels)."""
    return {id: surface for id, surface in pairs}.values()

def imports_validation(ctx, runner, spec, deps, **kwargs):
    """Validation of imports against the deps' names and exports; their files are not inputs."""
    surfaces = unique_surfaces([(dep.id, dep.surface) for dep in deps])
    check = check_spec(spec, surfaces, **kwargs)
    result = ctx.actions.declare_output("checked.json")
    ctx.actions.run(
        cmd_args(
            runner,
            "check",
            "--spec",
            ctx.actions.write_json("check.json", check, with_inputs = True),
            "--out",
            result.as_output(),
        ),
        env = node_action_env(ctx),
        category = "rolldown_check",
    )
    return result

def typecheck_validations(ctx, info, tsconfig, platforms, plugins, associates = []):
    """Validation of the library's types, unless the rule or the toolchain turned it off.

    Unlike the import check, this reads dependencies, because types come from their code. Of
    `plugins` it reads only the typings, which dependents do not see.
    """
    toolchain = ctx.attrs._toolchain[RolldownToolchainInfo]
    enabled = toolchain.default_typecheck if ctx.attrs.typecheck == None else ctx.attrs.typecheck
    if not enabled:
        return []
    typings, error = unique_artifact_map(
        info.id,
        "typings",
        [
            (".plugins/%s/%s" % (plugin.plugin_name, typing.short_path), typing)
            for plugin in plugins
            for typing in plugin.typings
        ],
    )
    if error:
        fail(error)
    spec = typecheck_spec(
        library = info.id,
        libraries = [library.spec for library in info.typed_libraries.traverse()],
        options = check_options(tsconfig, platforms),
        associates = associates,
        typings = typings,
    )
    result = ctx.actions.declare_output("typechecked.json")
    ctx.actions.run(
        cmd_args(
            toolchain.typechecker,
            "--spec",
            # `with_inputs = True` binds every source artifact and npm package directory named in
            # `spec` as action inputs so Weld materializes them and hashes them into the cache key.
            ctx.actions.write_json("typecheck.json", spec, with_inputs = True),
            "--out",
            result.as_output(),
        ),
        category = "rolldown_typecheck",
    )
    return [result]

def _compile(ctx, runner, spec):
    """Declares one action per mode; a build only runs the ones it needs."""
    spec_file = ctx.actions.write_json("compile.json", compile_spec(spec), with_inputs = True)
    compiled = {}
    for mode in MODES:
        out = ctx.actions.declare_output(mode, dir = True)
        ctx.actions.run(
            cmd_args(
                runner,
                "compile",
                "--spec",
                spec_file,
                "--mode",
                mode,
                "--out",
                out.as_output(),
            ),
            env = node_action_env(ctx),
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

def rolldown_lib(name, srcs, **kwargs):
    """Declares TypeScript, JavaScript, CSS, and assets that are imported together.

    Args:
      name: Target name.
      srcs: Every file the library owns, including stylesheets and assets.
      **kwargs: `plugins` (`rolldown_plugin` targets that change this library's own files), `runner`
        (a `rolldown_runner` to use instead of the toolchain's), `tsconfig` (a `tsconfig` target,
        which defaults to that of the plugins and then of the toolchain), `typecheck` (whether type
        errors fail the build, which defaults to the toolchain's), `deps`, `types` (packages that
        only provide types, such as `@types/react`), `keep_deps` (deps that may be unused),
        `module_name` (bare import name), `exports` (subpath to file; all files are public without
        it), `prebundle` (compile and cache this library on its own), `define`, `module_types`
        (extension to `code`, `css`, `json`, `text`, `dataurl`, or `url`), `side_effects` (files
        that must run when imported; by default each module is analyzed), `platforms` (`browser`,
        `node`, or `neutral`; all by default), `bundle_imports` (specifiers that the bundle's
        plugins provide), and common attributes.
    """
    _rolldown_lib(name = name, srcs = srcs, **kwargs)
