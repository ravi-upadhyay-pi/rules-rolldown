"""Load-time tests for the portable logic in `//starlark`."""

load(
    "//starlark:core.bzl",
    "bind_plugin_inputs",
    "bundle_spec",
    "check_spec",
    "compile_spec",
    "library_spec",
    "lower_plugins",
    "npm_spec",
    "plugin",
    "surface",
    "test_platform",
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
    assert_eq("types" in check["library"], False)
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

def _plugin_inputs_become_options():
    lowered = lower_plugins([
        plugin("banner", text = "hi"),
        plugin("html", modes = ["production"], inputs = {"template": ":page"}, title = "App"),
    ])
    bound = bind_plugin_inputs(lowered.uses, lowered.input_keys, ["app/page.html"])
    assert_eq([":page"], lowered.input_labels)
    assert_eq({"title": "App", "template": "app/page.html"}, bound[1]["options"])
    assert_eq({"text": "hi"}, bound[0]["options"])

def _test_platform_follows_env():
    assert_eq("browser", test_platform("t", "happy-dom", screenshot = False))
    assert_eq("browser", test_platform("t", "browser", screenshot = False))
    assert_eq("node", test_platform("t", "node", screenshot = False))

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
    _plugin_inputs_become_options()
    _test_platform_follows_env()
    _npm_transitive_handles_cycles()
