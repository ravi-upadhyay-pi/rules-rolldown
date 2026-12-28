"""The Bazel `rolldown_lib` rule."""

load("//bazel:cli.bzl", "CLI")
load("//bazel:providers.bzl", "RolldownInfo", "label_id")
load(
    "//starlark:core.bzl",
    "MODES",
    "PLATFORMS",
    "bind_plugin_inputs",
    "check_spec",
    "compile_spec",
    "library_spec",
    "logical_path",
    "lower_plugins",
    "surface",
    "typecheck_spec",
)

def _lower_typecheck(typecheck):
    """JSON of the `compilerOptions` in `typecheck`, or an empty string for `False`."""
    if type(typecheck) == "bool":
        return "{}" if typecheck else ""
    return json.encode(typecheck)

PLUGIN_ATTRS = {
    "plugins": attr.string(doc = "JSON list of plugin uses.", default = "[]"),
    "plugin_inputs": attr.label_list(allow_files = True),
    "plugin_input_keys": attr.string_list(),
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
    """Plugin uses with their input files filled in."""
    return bind_plugin_inputs(
        json.decode(getattr(ctx.attr, prefix + "plugins")),
        getattr(ctx.attr, prefix + "plugin_input_keys"),
        [file.path for file in getattr(ctx.files, prefix + "plugin_inputs")],
    )

def link_info(deps, spec, own_files, compiled, types = []):
    """Provider for a library, given its spec and `{mode: compiled directory}`."""
    deps = [dep[RolldownInfo] for dep in deps]
    typed = deps + [package[RolldownInfo] for package in types]
    record = struct(
        spec = json.encode(spec),
        development = compiled.get("development"),
        production = compiled.get("production"),
    )
    return RolldownInfo(
        id = spec["id"],
        name = spec["name"],
        surface = json.encode(surface(spec)),
        records = depset(
            [record],
            transitive = [dep.records for dep in deps],
            order = "postorder",
        ),
        raw_files = depset(own_files, transitive = [dep.raw_files for dep in deps]),
        type_records = depset(
            [struct(spec = record.spec)],
            transitive = [dep.type_records for dep in typed],
        ),
        type_files = depset(own_files, transitive = [dep.type_files for dep in typed]),
        mode_files = {
            mode: depset(
                [compiled[mode]] if compiled else own_files,
                transitive = [dep.mode_files[mode] for dep in deps],
            )
            for mode in MODES
        },
    )

def _rolldown_lib_impl(ctx):
    deps = [dep[RolldownInfo] for dep in ctx.attr.deps]
    own_files = ctx.files.srcs + ctx.files.plugin_inputs
    spec = library_spec(
        id = label_id(ctx.label),
        name = ctx.attr.module_name,
        srcs = {logical_path(file.short_path): file.path for file in ctx.files.srcs},
        exports = {
            subpath: logical_path(target.files.to_list()[0].short_path)
            for subpath, target in ctx.attr.exports.items()
        },
        deps = deps,
        types = [package[RolldownInfo] for package in ctx.attr.types],
        define = ctx.attr.define,
        tsconfig = json.decode(ctx.attr.tsconfig),
        module_types = ctx.attr.module_types,
        side_effects = [
            logical_path(file.short_path)
            for file in ctx.files.side_effects
        ] if ctx.attr.declares_side_effects else None,
        platforms = ctx.attr.platforms,
        plugins = bound_plugins(ctx),
        bundle_imports = ctx.attr.bundle_imports,
        keep_deps = [dep[RolldownInfo].id for dep in ctx.attr.keep_deps],
    )
    compiled = _compile(ctx, spec, own_files) if ctx.attr.prebundle else {}
    info = link_info(ctx.attr.deps, spec, own_files, compiled, types = ctx.attr.types)
    validations = [_check(ctx, spec, deps, own_files)]
    if ctx.attr.typecheck:
        validations.append(_typecheck(ctx, info))
    return [
        DefaultInfo(files = depset(compiled.values() or ctx.files.srcs)),
        OutputGroupInfo(_validation = depset(validations)),
        info,
    ]

def _check(ctx, spec, deps, own_files):
    """Checks imports against the deps' names and exports; their files are not inputs."""
    spec_file = ctx.actions.declare_file(ctx.label.name + ".check.json")
    check = check_spec(spec, [json.decode(dep.surface) for dep in deps])
    ctx.actions.write(spec_file, json.encode(check))
    result = ctx.actions.declare_file(ctx.label.name + ".checked.json")
    ctx.actions.run(
        executable = ctx.executable.cli,
        arguments = ["check", "--spec", spec_file.path, "--out", result.path],
        inputs = own_files + [spec_file],
        outputs = [result],
        mnemonic = "RolldownCheck",
        progress_message = "Checking imports of %{label}",
    )
    return result

def _typecheck(ctx, info):
    """Checks types. Unlike `_check`, this reads dependencies, because types come from their code."""
    spec = typecheck_spec(
        library = info.id,
        libraries = [json.decode(record.spec) for record in info.type_records.to_list()],
        options = json.decode(ctx.attr.typecheck),
    )
    spec_file = ctx.actions.declare_file(ctx.label.name + ".typecheck.json")
    ctx.actions.write(spec_file, json.encode(spec))
    result = ctx.actions.declare_file(ctx.label.name + ".typechecked.json")
    ctx.actions.run(
        executable = ctx.executable.typechecker,
        arguments = ["--spec", spec_file.path, "--out", result.path],
        inputs = depset([spec_file], transitive = [info.type_files]),
        outputs = [result],
        mnemonic = "RolldownTypecheck",
        progress_message = "Checking types of %{label}",
    )
    return result

def _compile(ctx, spec, own_files):
    """Declares one action per mode; a build only runs the ones it needs."""
    spec_file = ctx.actions.declare_file(ctx.label.name + ".compile.json")
    ctx.actions.write(spec_file, json.encode(compile_spec(spec)))
    compiled = {}
    for mode in MODES:
        out = ctx.actions.declare_directory("%s.%s" % (ctx.label.name, mode))
        ctx.actions.run(
            executable = ctx.executable.cli,
            arguments = ["compile", "--spec", spec_file.path, "--mode", mode, "--out", out.path],
            inputs = own_files + [spec_file],
            outputs = [out],
            mnemonic = "RolldownCompile",
            progress_message = "Compiling %%{label} for %s" % mode,
        )
        compiled[mode] = out
    return compiled

_rolldown_lib = rule(
    implementation = _rolldown_lib_impl,
    attrs = PLUGIN_ATTRS | {
        "srcs": attr.label_list(allow_files = True, mandatory = True),
        "deps": attr.label_list(providers = [RolldownInfo]),
        "keep_deps": attr.label_list(providers = [RolldownInfo]),
        "module_name": attr.string(),
        "exports": attr.string_keyed_label_dict(allow_files = True),
        "prebundle": attr.bool(),
        "define": attr.string_dict(),
        "tsconfig": attr.string(default = "{}"),
        "module_types": attr.string_dict(),
        "side_effects": attr.label_list(allow_files = True),
        "declares_side_effects": attr.bool(),
        "platforms": attr.string_list(default = PLATFORMS),
        "bundle_imports": attr.string_list(),
        "typecheck": attr.string(doc = "JSON of `compilerOptions`, or empty to skip."),
        "types": attr.label_list(providers = [RolldownInfo]),
        "cli": CLI,
        # Set only when needed, because naming it makes Bazel download its crates.
        "typechecker": attr.label(executable = True, cfg = "exec"),
    },
)

def rolldown_lib(
        name,
        srcs,
        plugins = [],
        tsconfig = {},
        side_effects = None,
        typecheck = False,
        **kwargs):
    """Declares TypeScript, JavaScript, CSS, and assets that are imported together.

    Args:
      name: Target name.
      srcs: Every file the library owns, including stylesheets and assets.
      plugins: `plugin(...)` uses that change this library's own files.
      tsconfig: `jsxImportSource`, `jsxFactory`, `jsxFragmentFactory`, `experimentalDecorators`.
      side_effects: Files that must run when imported; `[]` for none. By default each module is
        analyzed.
      typecheck: Whether to report type errors, or a dict of `compilerOptions` to check with.
      **kwargs: `deps`, `types` (packages that only provide types, such as `@types/react`),
        `keep_deps` (deps that may be unused), `module_name` (bare import name),
        `exports` (subpath to file; all files are public without it), `prebundle` (compile and
        cache this library on its own), `define`, `module_types` (extension to `code`, `css`,
        `json`, `text`, `dataurl`, or `url`), `platforms`, `bundle_imports` (specifiers that the
        bundle's plugins provide), `cli`, and common attributes.
    """
    _rolldown_lib(
        name = name,
        srcs = srcs,
        tsconfig = json.encode(tsconfig),
        side_effects = side_effects or [],
        declares_side_effects = side_effects != None,
        typecheck = _lower_typecheck(typecheck),
        typechecker = Label("//bazel:typechecker") if typecheck != False else None,
        **(plugin_kwargs(plugins) | kwargs)
    )
