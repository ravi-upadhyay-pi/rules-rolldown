"""Build-system-independent logic shared by the Bazel and Buck2 rules.

Functions here take and return plain values, so both adapters write identical specs for the runner.
"""

PLATFORMS = ["browser", "node"]
MODES = ["development", "production"]
FORMATS = ["esm", "cjs", "iife"]
TEST_ENVS = ["happy-dom", "node", "browser"]

def one_of(owner, name, value, allowed):
    """Fails unless `value` is in `allowed`."""
    if value not in allowed:
        fail("%s: `%s` must be one of %s, got %r" % (owner, name, ", ".join(allowed), value))

def plugin(name, modes = MODES, inputs = {}, **options):
    """Attaches a plugin to a library or bundle.

    Args:
      name: Name the plugin registered in the runner.
      modes: Modes in which the plugin runs.
      inputs: Option name to file label. The plugin receives the file's path as that option.
      **options: Remaining options, passed to the plugin.
    """
    for mode in modes:
        one_of("plugin(%r)" % name, "modes", mode, MODES)
    for option in inputs:
        if option in options:
            fail("plugin(%r): `%s` is both an input and an option" % (name, option))
    return struct(name = name, modes = modes, inputs = inputs, options = options)

def lower_plugins(plugins):
    """Splits plugins into JSON-friendly uses, input labels, and `index:option` keys per label."""
    uses = []
    labels = []
    keys = []
    for index, use in enumerate(plugins):
        uses.append({"name": use.name, "modes": use.modes, "options": use.options})
        for option, label in use.inputs.items():
            labels.append(label)
            keys.append("%d:%s" % (index, option))
    return struct(uses = uses, input_labels = labels, input_keys = keys)

def bind_plugin_inputs(uses, keys, paths):
    """Sets each plugin's file options now that their paths are known."""
    options = [dict(use["options"]) for use in uses]
    for key, path in zip(keys, paths):
        index, option = key.split(":")
        options[int(index)][option] = path
    return [
        {"name": use["name"], "modes": use["modes"], "options": options[index]}
        for index, use in enumerate(uses)
    ]

def logical_path(short_path):
    """A file's name in specs: stable across configurations and unique across repositories."""
    return "external/" + short_path[3:] if short_path.startswith("../") else short_path

def lower_exports(owner, exports, srcs):
    """Validates `exports` and returns subpath to logical path, or `None` when undeclared."""
    if not exports:
        return None
    for subpath, path in exports.items():
        if subpath != "." and not subpath.startswith("./"):
            fail("%s: export %r must be `.` or start with `./`" % (owner, subpath))
        if "*" in subpath:
            fail("%s: export %r must name one module; wildcards are not supported" % (owner, subpath))
        if path not in srcs:
            fail("%s: export %r points at %s, which is not in `srcs`" % (owner, subpath, path))
    return exports

def library_spec(
        id,
        name,
        srcs,
        exports,
        deps,
        define,
        tsconfig,
        module_types,
        side_effects,
        platforms,
        plugins,
        bundle_imports,
        keep_deps,
        types = []):
    """Describes a first-party library to the runner.

    Args:
      id: Target label.
      name: Bare import name, or empty.
      srcs: Logical path to file path.
      exports: Subpath to logical path.
      deps: Direct dependencies as `struct(id, name)`.
      define: Global name to JavaScript expression.
      tsconfig: Subset of `compilerOptions` that affects output.
      module_types: File extension to loader.
      side_effects: Logical paths that run on import, or `None` to analyze each module.
      platforms: Platforms the library supports.
      plugins: Result of `bind_plugin_inputs`.
      bundle_imports: Specifiers the bundle's plugins provide.
      keep_deps: Ids of deps exempt from the unused check.
      types: Packages that only provide types, as `struct(id, name)`.
    """
    if not srcs:
        fail("%s: `srcs` is empty" % id)
    if not platforms:
        fail("%s: `platforms` is empty" % id)
    for platform in platforms:
        one_of(id, "platforms", platform, PLATFORMS)
    return {
        "id": id,
        "name": name,
        "srcs": srcs,
        "exports": lower_exports(id, exports, srcs),
        "deps": dep_ids(id, deps),
        "types": dep_ids(id, types),
        "define": define,
        "tsconfig": tsconfig,
        "module_types": module_types,
        "side_effects": side_effects,
        "platforms": platforms,
        "plugins": plugins,
        "bundle_imports": bundle_imports,
        "keep_deps": keep_deps,
    }

def npm_spec(id, name, directory, deps, exports = {}):
    """Describes an npm package to the runner.

    Args:
      id: Target label.
      name: Import name.
      directory: Directory containing `package.json`.
      deps: Import name to id.
      exports: Subpath to file in `directory`, taking precedence over `package.json`.
    """
    return {
        "id": id,
        "name": name,
        "directory": directory,
        "deps": deps,
        "exports": exports,
    }

def _by_kind(specs):
    """Separates library specs from npm package specs, as the runner reads them."""
    return {
        "libraries": [spec for spec in specs if "directory" not in spec],
        "packages": [spec for spec in specs if "directory" in spec],
    }

def dep_ids(owner, deps):
    """Maps each dep's import name to its id. Deps without a name are keyed by id."""
    ids = {}
    for dep in deps:
        key = dep.name or dep.id
        if ids.get(key, dep.id) != dep.id:
            fail("%s: `deps` has two libraries named %r: %s and %s" % (owner, key, ids[key], dep.id))
        ids[key] = dep.id
    return ids

def compile_spec(spec):
    """The part of a library spec that affects compiled output, leaving out all dependencies."""
    unused = ["deps", "types", "keep_deps", "platforms", "side_effects", "bundle_imports", "exports", "name"]
    return {key: value for key, value in spec.items() if key not in unused}

def surface(spec):
    """What dependents need to check their imports: names and exports, but no file locations."""
    if "directory" in spec:
        return npm_spec(id = spec["id"], name = spec["name"], directory = "", deps = {})
    return {
        "id": spec["id"],
        "name": spec["name"],
        "srcs": {path: "" for path in spec["srcs"]},
        "exports": spec["exports"],
    }

def _without_types(spec):
    """Returns a library spec without `types`, so non-typecheck actions keep stable cache keys."""
    return {key: value for key, value in spec.items() if key != "types"}

def check_spec(library, deps):
    """Describes an import check of the spec `library` against its deps' `surface`s."""
    return {"library": _without_types(library)} | _by_kind(deps)

def typecheck_spec(library, libraries, options):
    """Describes a type check to the runner.

    Args:
      library: Id of the library to check.
      libraries: Specs of every library and package that its types can refer to.
      options: `compilerOptions` to add to the defaults.
    """
    return {
        "library": library,
        "options": options,
    } | _by_kind(libraries)

def bundle_spec(
        label,
        entries,
        libraries,
        platform,
        mode,
        format = "esm",
        target = "",
        define = {},
        plugins = [],
        minify = False,
        sourcemap = False,
        single_file = False,
        strict_execution_order = False,
        static_files = {},
        associates = [],
        allow_node_builtins = False):
    """Describes a bundle, dev server, or test to the runner.

    Args:
      label: Target label, for messages.
      entries: Output name to `struct(library, path)`; a `path` of `None` means the `.` export.
      libraries: Specs of every library and package in the link, dependencies first.
      platform: `browser` or `node`.
      mode: `development` or `production`.
      format: Module format of the output.
      target: Oldest supported runtime, such as `es2020`.
      define: Constants for all code that its library did not already define.
      plugins: Result of `bind_plugin_inputs`.
      minify: Whether to minify.
      sourcemap: Whether to write source maps.
      single_file: Whether dynamic imports are inlined.
      strict_execution_order: Whether import order is exact across chunks, for larger output.
      static_files: Output path to file path.
      associates: Ids of libraries whose private files the entries may import.
      allow_node_builtins: Whether browser code may import `node:` modules, for tests.
    """
    one_of(label, "platform", platform, PLATFORMS)
    one_of(label, "mode", mode, MODES)
    one_of(label, "format", format, FORMATS)
    if not entries:
        fail("%s: `entries` is empty" % label)
    by_kind = _by_kind(libraries)
    by_kind["libraries"] = [_without_types(spec) for spec in by_kind["libraries"]]
    return {
        "label": label,
        "entries": {
            name: {"library": entry.library, "path": entry.path}
            for name, entry in entries.items()
        },
        "platform": platform,
        "mode": mode,
        "format": format,
        "target": target,
        "define": define,
        "plugins": plugins,
        "minify": minify,
        "sourcemap": sourcemap,
        "single_file": single_file,
        "strict_execution_order": strict_execution_order,
        "static_files": static_files,
        "associates": associates,
        "allow_node_builtins": allow_node_builtins,
    } | by_kind

def test_platform(owner, env, screenshot):
    """Validates a test's environment and returns the platform it links for."""
    one_of(owner, "env", env, TEST_ENVS)
    if screenshot and env != "browser":
        fail("%s: `screenshot` needs `env = \"browser\"`" % owner)
    return "node" if env == "node" else "browser"

def render_cli_main(crates):
    """Rust source of a runner that adds plugin crates to the stock ones."""
    register = ["banner_plugin", "html_plugin"] + crates
    return """use std::process::ExitCode;

fn main() -> ExitCode {
    rules_rolldown::main(&[%s])
}
""" % ", ".join([crate + "::register" for crate in register])
