"""Providers passed between the Buck2 rules."""

# Holds a `linkable` per library.
LibrarySet = transitive_set()

RolldownInfo = provider(
    doc = "A library that can be linked.",
    fields = {
        "id": provider_field(str),
        "name": provider_field(str),
        "surface": provider_field(dict),
        "libraries": provider_field(LibrarySet),
        # `libraries` plus the packages that only provide types.
        "typed_libraries": provider_field(LibrarySet),
    },
)

NpmPackageInfo = provider(
    doc = "One unpacked npm package, without its dependencies.",
    fields = {
        "id": provider_field(str),
        "name": provider_field(str),
        "library": provider_field(LibrarySet),
    },
)

TsConfigInfo = provider(
    doc = "TypeScript compiler options.",
    fields = {
        # Option name to value, leaving out options that were not set.
        "options": provider_field(dict),
    },
)

RolldownPluginInfo = provider(
    doc = "A plugin that libraries and bundles can attach.",
    fields = {
        # Name that the plugin registers in the runner.
        "plugin_name": provider_field(str),
        # Whether every runner contains the plugin.
        "builtin": provider_field(bool),
        # Label and crate name of the Rust library, unless `builtin`.
        "rust_lib": provider_field(typing.Any),
        "crate_name": provider_field(str | None),
        # `lib`, `bundle`, or `both`.
        "scope": provider_field(str),
        "modes": provider_field(list[str]),
        "tsconfig": provider_field(TsConfigInfo | None),
        "typings": provider_field(list[Artifact]),
        "virtual_modules": provider_field(list[str]),
        # npm packages.
        "runtime_deps": provider_field(list[Dependency]),
        # Name to `RunInfo`, or to a file that is not runnable by itself.
        "tools": provider_field(dict[str, RunInfo | Artifact]),
        "default_inputs": provider_field(dict[str, Artifact]),
        "options": provider_field(dict),
    },
)

def linkable(spec, compiled = {}, has_custom_plugins = False):
    """An entry of `LibrarySet`.

    Args:
      spec: Spec of a library or package, with artifacts as paths.
      compiled: Mode to compiled directory.
      has_custom_plugins: Whether compiling needs plugins that the stock runner lacks.
    """
    return struct(spec = spec, compiled = compiled, has_custom_plugins = has_custom_plugins)

def label_id(label):
    """Formats a label without its configuration."""
    return str(label.raw_target())

def owned_path(ctx, artifact):
    """An artifact's logical path, scoped by cell and package."""
    path = ctx.label.package + "/" + artifact.short_path if ctx.label.package else artifact.short_path
    return ctx.label.cell + "/" + path if ctx.label.cell else path

def unique_artifact_map(owner, field, pairs):
    """Builds a path-to-artifact dict, returning `(map, error)` if two entries share a path."""
    result = {}
    for path, artifact in pairs:
        if path in result:
            return None, "%s: duplicate `%s` path %r" % (owner, field, path)
        result[path] = artifact
    return result, None
