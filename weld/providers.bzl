"""Providers passed between the Weld rules."""

# Holds a `linkable` per library.
LibrarySet = transitive_set()

RolldownInfo = provider(
    doc = "A library that can be linked.",
    fields = [
        "id",
        "name",
        "surface",
        "libraries",
        # `libraries` plus the packages that only provide types.
        "typed_libraries",
    ],
)

NpmPackageInfo = provider(
    doc = "One unpacked npm package, without its dependencies.",
    fields = [
        "id",
        "name",
        "library",
    ],
)

TsConfigInfo = provider(
    doc = "TypeScript compiler options.",
    fields = [
        # Option name to value, leaving out options that were not set.
        "options",
    ],
)

RolldownPluginInfo = provider(
    doc = "A plugin that libraries and bundles can attach.",
    fields = [
        # Name that the plugin registers in the runner.
        "plugin_name",
        # Whether every runner contains the plugin.
        "builtin",
        # Label and crate name of the Rust library, unless `builtin`.
        "rust_lib",
        "crate_name",
        # `lib`, `bundle`, or `both`.
        "scope",
        "modes",
        "tsconfig",
        "typings",
        "virtual_modules",
        # `struct(label, rolldown, npm_package)` entries for npm packages.
        "runtime_deps",
        # Name to `RunInfo`, or to a file that is not runnable by itself.
        "tools",
        "default_inputs",
        "options",
    ],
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
    """Formats a label without its configuration, including `label.repo` for root targets."""
    raw = str(label.raw_target())
    repo = getattr(label, "repo", "") or ""
    return "@" + repo + raw if raw.startswith("//") and repo else raw

def owned_path(ctx, artifact):
    """An artifact's logical path, scoped by repo and package."""
    repo = getattr(ctx.label, "repo", "") or ""
    path = ctx.label.package + "/" + artifact.short_path if ctx.label.package else artifact.short_path
    return repo + "/" + path if repo else path

def unique_artifact_map(owner, field, pairs):
    """Builds a path-to-artifact dict, returning `(map, error)` if two entries share a path."""
    result = {}
    for path, artifact in pairs:
        if path in result:
            return None, "%s: duplicate `%s` path %r" % (owner, field, path)
        result[path] = artifact
    return result, None
