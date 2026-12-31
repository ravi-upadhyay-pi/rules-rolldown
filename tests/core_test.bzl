"""Load-time tests for the portable logic in `//starlark`."""

load(
    "//starlark:core.bzl",
    "bundle_spec",
    "check_spec",
    "compile_spec",
    "library_spec",
    "npm_spec",
    "prebundled_spec",
    "surface",
    "test_entries",
    "test_entries_error",
    "test_platform",
    "typecheck_spec",
)
load("//starlark:npm.bzl", "npm_transitive")
load(":assert_eq.bzl", "assert_eq")

def _library(**overrides):
    fields = {
        "id": "//ui",
        "name": "@app/ui",
        "srcs": {"ui/ui.ts": "out/ui/ui.ts"},
        "exports": {".": "ui/ui.ts"},
        "deps": [struct(id = "//react", name = "react"), struct(id = "//shared", name = "")],
        "define": {},
        "tsconfig": {},
        "module_types": {},
        "side_effects": None,
        "platforms": ["browser"],
        "plugins": [],
        "bundle_imports": [],
        "keep_deps": [],
    }
    return library_spec(**(fields | overrides))

def _library_spec_names_deps():
    assert_eq({"react": "//react", "//shared": "//shared"}, _library()["deps"])

def _compile_spec_omits_deps():
    changed = _library(
        deps = [struct(id = "//other", name = "other")],
        types = [struct(id = "//@types/other", name = "@types/other")],
        keep_deps = ["//other"],
    )
    assert_eq(compile_spec(_library()), compile_spec(changed))
    assert_eq("deps" in compile_spec(changed), False)
    assert_eq("types" in compile_spec(changed), False)

def _surface_omits_locations():
    assert_eq("out/" in json.encode(surface(_library())), False)

def _check_spec_separates_packages():
    package = npm_spec(id = "//react", name = "react", directory = "out/react", deps = {})
    library = _library(types = [struct(id = "//@types/react", name = "@types/react")])
    check = check_spec(library, [surface(_library(id = "//shared")), surface(package)])
    assert_eq(["//shared"], [spec["id"] for spec in check["libraries"]])
    assert_eq(["//react"], [spec["id"] for spec in check["packages"]])
    assert_eq({"@types/react": "//@types/react"}, check["library"]["types"])
    assert_eq("out/" in json.encode(check["packages"]), False)

def _bundle_spec_omits_types():
    library = _library(types = [struct(id = "//@types/react", name = "@types/react")])
    bundle = bundle_spec(
        label = "//app",
        entries = {"main": struct(library = "//ui", path = None)},
        libraries = [library],
        platform = "browser",
        mode = "production",
    )
    assert_eq("types" in bundle["libraries"][0], False)

def _prebundled_spec_omits_what_compiling_reads():
    library = _library(plugins = [{"name": "solid", "options": {"wasm": "out/solid.wasm"}}])
    prebundled = prebundled_spec(library, "out/compiled")
    assert_eq("out/compiled", prebundled["compiled"])
    assert_eq({"ui/ui.ts": ""}, prebundled["srcs"])
    assert_eq("plugins" in prebundled, False)

def _typecheck_spec_omits_plugins():
    library = _library(plugins = [{"name": "solid", "options": {"wasm": "out/solid.wasm"}}])
    check = typecheck_spec("//ui", [library], {})
    assert_eq("solid" in json.encode(check), False)

def _typecheck_spec_shows_typings_to_checked_library_only():
    libraries = [_library(), _library(id = "//app", srcs = {"app/app.ts": "out/app.ts"}, exports = {})]
    check = typecheck_spec("//app", libraries, {}, typings = {".plugins/solid/solid.d.ts": "out/solid.d.ts"})
    assert_eq(["ui/ui.ts"], check["libraries"][0]["srcs"].keys())
    assert_eq(["app/app.ts", ".plugins/solid/solid.d.ts"], check["libraries"][1]["srcs"].keys())

def _test_platform_follows_env():
    assert_eq("browser", test_platform("t", "happy-dom", screenshot = False))
    assert_eq("browser", test_platform("t", "browser", screenshot = False))
    assert_eq("node", test_platform("t", "node", screenshot = False))

def _test_entries_are_called_like_files():
    paths = ["ui/a.test.tsx", "ui/b.test.ts", "app/b.test.ts", "ui/helper.ts", "my.test.d/c.ts"]
    assert_eq(
        {"a.test": "ui/a.test.tsx", "ui/b.test": "ui/b.test.ts", "app/b.test": "app/b.test.ts"},
        test_entries(paths),
    )

def _test_entries_rejects_duplicate_stems():
    assert_eq(None, test_entries_error(["ui/a.test.tsx", "ui/b.test.ts", "app/b.test.ts"]))
    assert_eq(
        "ui/a.test.ts and ui/a.test.tsx both produce test entry ui/a.test",
        test_entries_error(["ui/a.test.ts", "ui/a.test.tsx"]),
    )

def _npm_transitive_handles_cycles():
    packages = {
        "a": {"deps": {"b": "b"}},
        "b": {"deps": {"a": "a", "c": "c"}},
        "c": {"deps": {}},
        "unrelated": {"deps": {}},
    }
    assert_eq(["a", "b", "c"], npm_transitive(packages, "a"))
    assert_eq(["b", "a", "c"], npm_transitive(packages, "b"))

def check_core_helpers():
    """Runs every test in this file."""
    _library_spec_names_deps()
    _compile_spec_omits_deps()
    _surface_omits_locations()
    _check_spec_separates_packages()
    _bundle_spec_omits_types()
    _prebundled_spec_omits_what_compiling_reads()
    _typecheck_spec_omits_plugins()
    _typecheck_spec_shows_typings_to_checked_library_only()
    _test_platform_follows_env()
    _test_entries_are_called_like_files()
    _test_entries_rejects_duplicate_stems()
    _npm_transitive_handles_cycles()
