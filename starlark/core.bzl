"""Build-system-independent logic behind the rules.

Functions here take and return plain values, so rules for any build system can write the same specs
for the runner.
"""

PLATFORMS = ["browser", "node", "neutral"]
MODES = ["development", "production"]
SCOPES = ["lib", "bundle", "both"]
FORMATS = ["esm", "cjs", "iife"]
TEST_ENVS = ["happy-dom", "node", "browser"]
JSX = ["react-jsx", "react-jsxdev", "react", "preserve"]
TARGETS = ["es%d" % year for year in range(2015, 2027)] + ["esnext"]
LIBS = """
    es5 es2015 es2016 es2017 es2018 es2019 es2020 es2021 es2022 es2023 es2024 es2025 es2026 esnext
    dom dom.iterable dom.asynciterable
    webworker webworker.importscripts webworker.iterable webworker.asynciterable
    scripthost decorators decorators.legacy
    es2015.core es2015.collection es2015.generator es2015.iterable es2015.promise es2015.proxy
    es2015.reflect es2015.symbol es2015.symbol.wellknown
    es2016.array.include es2016.intl
    es2017.arraybuffer es2017.date es2017.intl es2017.object es2017.sharedmemory es2017.string
    es2017.typedarrays
    es2018.asyncgenerator es2018.asynciterable es2018.intl es2018.promise es2018.regexp
    es2019.array es2019.intl es2019.object es2019.string es2019.symbol
    es2020.bigint es2020.date es2020.intl es2020.number es2020.promise es2020.sharedmemory
    es2020.string es2020.symbol.wellknown
    es2021.intl es2021.promise es2021.string es2021.weakref
    es2022.array es2022.error es2022.intl es2022.object es2022.regexp es2022.string
    es2023.array es2023.collection es2023.intl
    es2024.arraybuffer es2024.collection es2024.object es2024.promise es2024.regexp
    es2024.sharedmemory es2024.string
    es2025.collection es2025.float16 es2025.intl es2025.iterator es2025.promise es2025.regexp
    es2026.array es2026.collection es2026.error es2026.iterator es2026.json es2026.math
    es2026.typedarrays
    esnext.array esnext.asynciterable esnext.bigint esnext.collection esnext.date esnext.decorators
    esnext.disposable esnext.error esnext.float16 esnext.intl esnext.iterator esnext.modulesource
    esnext.object esnext.promise esnext.regexp esnext.sharedmemory esnext.string esnext.symbol
    esnext.temporal esnext.typedarrays esnext.weakref
""".split()

# `tsconfig` options that change compiled JavaScript, and so are inputs of compiling.
EMIT_OPTIONS = [
    "jsx",
    "jsx_import_source",
    "jsx_factory",
    "jsx_fragment_factory",
    "experimental_decorators",
    "emit_decorator_metadata",
    "use_define_for_class_fields",
    "verbatim_module_syntax",
    "strict",
    "target",
]

# `tsconfig` options that only affect type checking.
CHECK_OPTIONS = [
    "lib",
    "isolated_declarations",
    "no_unchecked_indexed_access",
    "exact_optional_property_types",
    "no_unchecked_side_effect_imports",
    "erasable_syntax_only",
]

def one_of(owner, name, value, allowed):
    """Fails unless `value` is in `allowed`."""
    if value not in allowed:
        fail("%s: `%s` must be one of %s, got %r" % (owner, name, ", ".join(allowed), value))

def tsconfig_error(options):
    """Returns what is wrong with a complete set of `tsconfig` options, or `None`."""
    for name in options:
        if name not in EMIT_OPTIONS + CHECK_OPTIONS:
            return "`%s` is not a tsconfig option" % name
    values = [("jsx", options.get("jsx", JSX[0]), JSX), ("target", options.get("target", "esnext"), TARGETS)]
    for name, value, allowed in values + [("lib", lib, LIBS) for lib in options.get("lib", [])]:
        if value not in allowed:
            return "`%s` must be one of %s, got %r" % (name, ", ".join(allowed), value)
    if options.get("lib") == []:
        return "`lib` is empty"
    if options.get("jsx_import_source") == "":
        return "`jsx_import_source` is empty"
    for name in ["jsx_factory", "jsx_fragment_factory"]:
        if name in options and not _is_qualified_name(options[name]):
            return "`%s` must be a name such as `h` or `React.createElement`, got %r" % (name, options[name])
    if "jsx_factory" in options and options.get("jsx") not in ["react", "preserve"]:
        return "`jsx_factory` needs `jsx = \"react\"` or `jsx = \"preserve\"`"
    if "jsx_import_source" in options and options.get("jsx") == "react":
        return "`jsx_import_source` has no effect with `jsx = \"react\"`"
    if "jsx_fragment_factory" in options and "jsx_factory" not in options:
        return "`jsx_fragment_factory` needs `jsx_factory`"
    if options.get("emit_decorator_metadata") and not options.get("experimental_decorators"):
        return "`emit_decorator_metadata` needs `experimental_decorators`"
    if options.get("exact_optional_property_types") and not options.get("strict", True):
        return "`exact_optional_property_types` needs `strict`"
    return None

def _is_qualified_name(value):
    parts = value.replace("_", "a").replace("$", "a").split(".")
    return all([part.isalnum() and not part[0].isdigit() for part in parts])

def merge_tsconfig(owner, parent, overrides):
    """Adds the `overrides` that are not `None` to the `parent` options, and validates the result."""
    options = parent | {name: value for name, value in overrides.items() if value != None}
    error = tsconfig_error(options)
    if error:
        fail("%s: %s" % (owner, error))
    return options

def emit_options(tsconfig):
    """The options in `tsconfig` that affect compiled output."""
    return {name: tsconfig[name] for name in EMIT_OPTIONS if name in tsconfig}

def check_options(tsconfig, platforms):
    """The options in `tsconfig` that only affect type checking of code for `platforms`.

    Without `lib`, only code that never runs outside browsers sees the globals of the DOM.
    """
    lib = ["esnext", "dom", "dom.iterable"] if platforms == ["browser"] else ["esnext"]
    return {"lib": lib} | {name: tsconfig[name] for name in CHECK_OPTIONS if name in tsconfig}

def _claims_overlap(first, second):
    """Whether two entries of `virtual_modules` can name the same module."""
    if first.endswith("*") and second.endswith("*"):
        return first[:-1].startswith(second[:-1]) or second[:-1].startswith(first[:-1])
    if second.endswith("*"):
        first, second = second, first
    return second.startswith(first[:-1]) if first.endswith("*") else first == second

def virtual_patterns_error(field, patterns):
    """Returns why a `virtual_modules` or `bundle_imports` pattern list is invalid, or `None`."""
    for pattern in patterns:
        prefix = pattern[:-1] if pattern.endswith("*") else pattern
        if pattern in ["", "*"] or "*" in prefix:
            return "`%s` must be names, or prefixes followed by one `*`, got %r" % (field, pattern)
        is_path = (
            pattern.startswith("/")
            or prefix in [".", ".."]
            or pattern.startswith("./")
            or pattern.startswith("../")
            or "/../" in prefix
            or prefix.endswith("/..")
        )
        if is_path:
            return "`%s` cannot contain filesystem paths, got %r" % (field, pattern)
    return None

def plugin_error(plugin):
    """Returns what is wrong with a `RolldownPluginInfo` by itself, or `None`."""
    if plugin.scope not in SCOPES:
        return "`scope` must be one of %s, got %r" % (", ".join(SCOPES), plugin.scope)
    if not plugin.modes:
        return "`modes` is empty"
    for mode in plugin.modes:
        if mode not in MODES:
            return "`modes` must be from %s, got %r" % (", ".join(MODES), mode)
    error = virtual_patterns_error("virtual_modules", plugin.virtual_modules)
    if error:
        return error
    for option in plugin.default_inputs:
        if option in plugin.options:
            return "`%s` is in both `default_inputs` and `options`" % option
    if plugin.scope == "bundle" and (plugin.runtime_deps or plugin.tsconfig):
        return "`runtime_deps` and `tsconfig` apply to libraries, so they need `scope = \"lib\"` or `scope = \"both\"`"
    return None

def plugins_error(phase, plugins):
    """Returns why `plugins` cannot run together in `phase` (`lib`, `bundle`, or `None` for any), or `None`."""
    names = []
    claims = []
    for plugin in plugins:
        name = plugin.plugin_name
        if phase != None and plugin.scope not in [phase, "both"]:
            rules = {"bundle": "`rolldown_bundle`", "lib": "`rolldown_lib`"}
            return "plugin `%s` has `scope = %r`; attach it to a %s instead" % (name, plugin.scope, rules[plugin.scope])
        if name in names:
            return "two plugins are named `%s`" % name
        for claim in plugin.virtual_modules:
            for other, owner in claims:
                if _claims_overlap(claim, other):
                    return "plugins `%s` and `%s` both provide virtual modules: %r and %r" % (owner, name, other, claim)
        names.append(name)
        claims += [(claim, name) for claim in plugin.virtual_modules]
    return None

def plugin_use(plugin, node, may_match_nothing = False):
    """Describes an attached plugin to the runner.

    Args:
      plugin: `RolldownPluginInfo`.
      node: Command that runs Node.js, which only custom plugins receive.
      may_match_nothing: Whether the library may lack files for the plugin.
    """
    use = {
        "name": plugin.plugin_name,
        "modes": plugin.modes,
        "options": plugin.options | plugin.default_inputs,
        "inputs": plugin.default_inputs.values(),
        "virtual_modules": plugin.virtual_modules,
        "tools": plugin.tools,
        "may_match_nothing": may_match_nothing,
    }
    return use if plugin.builtin else use | {"node": node}

def plugin_tsconfig(plugins):
    """The `tsconfig` that `plugins` provide or `None`, and an error if they disagree or `None`."""
    providers = [plugin for plugin in plugins if plugin.tsconfig]
    for plugin in providers[1:]:
        if plugin.tsconfig.options != providers[0].tsconfig.options:
            return None, "plugins `%s` and `%s` provide different `tsconfig`s; set `tsconfig` to choose" % (
                providers[0].plugin_name,
                plugin.plugin_name,
            )
    return providers[0].tsconfig if providers else None, None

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
      tsconfig: Result of `emit_options`.
      module_types: File extension to loader.
      side_effects: Logical paths that run on import, or `None` to analyze each module.
      platforms: Platforms the library supports.
      plugins: Results of `plugin_use`.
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
    error = virtual_patterns_error("bundle_imports", bundle_imports)
    if error:
        fail("%s: %s" % (id, error))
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

def _without(spec, field):
    """Returns a spec without `field`, so actions that do not read it keep stable cache keys."""
    return {key: value for key, value in spec.items() if key != field}

def prebundled_spec(spec, compiled):
    """A library spec that links the directory `compiled`, without what only compiling needs.

    Sources matter only by name, and plugins not at all, so neither are inputs of the link.
    """
    return _without(spec, "plugins") | {
        "compiled": compiled,
        "srcs": {path: "" for path in spec["srcs"]},
    }

def check_spec(library, deps, associates = [], allow_node_builtins = False):
    """Describes an import check to the runner.

    Args:
      library: Spec of the library to check.
      deps: The `surface`s of its deps.
      associates: Ids of deps whose private files the library may import, for tests.
      allow_node_builtins: Whether browser code may import `node:` modules, for tests.
    """
    return {
        "library": library,
        "associates": associates,
        "allow_node_builtins": allow_node_builtins,
    } | _by_kind(deps)

def typecheck_spec(library, libraries, options, associates = [], typings = {}):
    """Describes a type check to the type checker, which runs no plugins.

    Args:
      library: Id of the library to check.
      libraries: Specs of every library and package that its types can refer to.
      options: Result of `check_options`.
      associates: Ids of libraries whose private files the library may import.
      typings: Logical path to `.d.ts` file that only the checked library sees.
    """
    specs = [_without(spec, "plugins") for spec in libraries]
    libraries = [
        spec | {"srcs": spec["srcs"] | typings} if spec["id"] == library else spec
        for spec in specs
    ]
    return {
        "library": library,
        "options": options,
        "associates": associates,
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
        output = {},
        single_file = False,
        strict_execution_order = False,
        static_files = {},
        associates = [],
        allow_node_builtins = False,
        url_assets = False,
        lazy_barrel = False,
        fail_on_warnings = False,
        stable_stylesheets = False,
        omit_css = False):
    """Describes a bundle, dev server, or test to the runner.

    Args:
      label: Target label, for messages.
      entries: Output name to `struct(library, path)`; a `path` of `None` means the `.` export.
      libraries: Specs of every library and package in the link, dependencies first.
      platform: `browser`, `node`, or `neutral`.
      mode: `development` or `production`.
      format: Module format of the output.
      target: Oldest supported runtime, such as `es2020`.
      define: Constants for all code that its library did not already define.
      plugins: Results of `plugin_use`.
      output: Result of `output_fields`.
      single_file: Whether dynamic imports are inlined.
      strict_execution_order: Whether import order is exact across chunks, for larger output.
      static_files: Output path to file path.
      associates: Ids of libraries whose private files the entries may import.
      allow_node_builtins: Whether browser code may import `node:` modules, for tests.
      url_assets: Whether files in `new URL("…", import.meta.url)` are copied.
      lazy_barrel: Whether to skip unused parts of modules that only export from others.
      fail_on_warnings: Whether warnings are errors.
      stable_stylesheets: Whether entries without styles have an empty stylesheet.
      omit_css: Whether to leave out all stylesheets.
    """
    one_of(label, "platform", platform, PLATFORMS)
    one_of(label, "mode", mode, MODES)
    one_of(label, "format", format, FORMATS)
    if not entries:
        fail("%s: `entries` is empty" % label)
    by_kind = _by_kind(libraries)
    by_kind["libraries"] = [_without(spec, "types") for spec in by_kind["libraries"]]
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
        "single_file": single_file,
        "strict_execution_order": strict_execution_order,
        "static_files": static_files,
        "associates": associates,
        "allow_node_builtins": allow_node_builtins,
        "url_assets": url_assets,
        "lazy_barrel": lazy_barrel,
        "fail_on_warnings": fail_on_warnings,
        "stable_stylesheets": stable_stylesheets,
        "omit_css": omit_css,
    } | output | by_kind

def test_platform(owner, env, screenshot):
    """Validates a test's environment and returns the platform it links for."""
    one_of(owner, "env", env, TEST_ENVS)
    if screenshot and env != "browser":
        fail("%s: `screenshot` needs `env = \"browser\"`" % owner)
    return "node" if env == "node" else "browser"

def test_entries_error(srcs):
    """Error if two `*.test.*` files in `srcs` share the same entry path."""
    stems = {}
    for path in srcs:
        if ".test." not in path.split("/")[-1]:
            continue
        stem = path.rsplit(".", 1)[0]
        if stem in stems:
            return "{} and {} both produce test entry {}".format(stems[stem], path, stem)
        stems[stem] = path
    return None

def test_entries(srcs):
    """Entry names of a test's `*.test.*` files, to their paths.

    An entry is called like its file, such as `button.test`, or like the whole path where several
    files have the same name.
    """
    error = test_entries_error(srcs)
    if error:
        fail(error)
    stems = {path: path.rsplit(".", 1)[0] for path in srcs if ".test." in path.split("/")[-1]}
    names = [stem.split("/")[-1] for stem in stems.values()]
    is_unique = lambda name: len([other for other in names if other == name]) == 1
    return {
        name if is_unique(name) else stem: path
        for name, (path, stem) in zip(names, stems.items())
    }

def render_runner_main(crates):
    """Rust source of a runner that adds plugin crates to the built-in ones."""
    register = ["banner_plugin", "html_plugin"] + crates
    return """use std::process::ExitCode;

fn main() -> ExitCode {
    rules_rolldown::main(&[%s])
}
""" % ", ".join([crate + "::register" for crate in register])
