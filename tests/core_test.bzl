"""Unit tests for the shared Starlark core."""

load("@bazel_skylib//lib:unittest.bzl", "asserts", "unittest")
load(
    "//starlark:core.bzl",
    "bind_plugin_inputs",
    "bundle_spec",
    "check_spec",
    "compile_spec",
    "library_spec",
    "logical_path",
    "lower_plugins",
    "npm_spec",
    "plugin",
    "surface",
    "test_platform",
)
load("//starlark:npm.bzl", "npm_transitive")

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

def _library_spec_names_deps_test_impl(ctx):
    env = unittest.begin(ctx)
    asserts.equals(env, {"react": "//react", "//shared": "//shared"}, _library()["deps"])
    return unittest.end(env)

def _compile_spec_omits_deps_test_impl(ctx):
    env = unittest.begin(ctx)
    changed = _library(
        deps = [struct(id = "//other", name = "other")],
        types = [struct(id = "//@types/other", name = "@types/other")],
        keep_deps = ["//other"],
    )
    asserts.equals(env, compile_spec(_library()), compile_spec(changed))
    asserts.false(env, "deps" in compile_spec(changed))
    asserts.false(env, "types" in compile_spec(changed))
    return unittest.end(env)

def _surface_omits_locations_test_impl(ctx):
    env = unittest.begin(ctx)
    asserts.false(env, "out/" in json.encode(surface(_library())))
    return unittest.end(env)

def _check_spec_separates_packages_test_impl(ctx):
    env = unittest.begin(ctx)
    package = npm_spec(id = "//react", name = "react", directory = "out/react", deps = {})
    library = _library(types = [struct(id = "//@types/react", name = "@types/react")])
    check = check_spec(library, [surface(_library(id = "//shared")), surface(package)])
    asserts.equals(env, ["//shared"], [spec["id"] for spec in check["libraries"]])
    asserts.equals(env, ["//react"], [spec["id"] for spec in check["packages"]])
    asserts.false(env, "types" in check["library"])
    asserts.false(env, "out/" in json.encode(check["packages"]))
    return unittest.end(env)

def _bundle_spec_omits_types_test_impl(ctx):
    env = unittest.begin(ctx)
    library = _library(types = [struct(id = "//@types/react", name = "@types/react")])
    bundle = bundle_spec(
        label = "//app",
        entries = {"main": struct(library = "//ui", path = None)},
        libraries = [library],
        platform = "browser",
        mode = "production",
    )
    asserts.false(env, "types" in bundle["libraries"][0])
    return unittest.end(env)

def _plugin_inputs_become_options_test_impl(ctx):
    env = unittest.begin(ctx)
    lowered = lower_plugins([
        plugin("banner", text = "hi"),
        plugin("html", modes = ["production"], inputs = {"template": ":page"}, title = "App"),
    ])
    bound = bind_plugin_inputs(lowered.uses, lowered.input_keys, ["app/page.html"])
    asserts.equals(env, [":page"], lowered.input_labels)
    asserts.equals(env, {"title": "App", "template": "app/page.html"}, bound[1]["options"])
    asserts.equals(env, {"text": "hi"}, bound[0]["options"])
    return unittest.end(env)

def _logical_path_names_external_files_test_impl(ctx):
    env = unittest.begin(ctx)
    asserts.equals(env, "ui/ui.ts", logical_path("ui/ui.ts"))
    asserts.equals(env, "external/repo/ui.ts", logical_path("../repo/ui.ts"))
    return unittest.end(env)

def _test_platform_follows_env_test_impl(ctx):
    env = unittest.begin(ctx)
    asserts.equals(env, "browser", test_platform("t", "happy-dom", screenshot = False))
    asserts.equals(env, "browser", test_platform("t", "browser", screenshot = False))
    asserts.equals(env, "node", test_platform("t", "node", screenshot = False))
    return unittest.end(env)

def _npm_transitive_handles_cycles_test_impl(ctx):
    env = unittest.begin(ctx)
    packages = {
        "a": {"deps": {"b": "b"}},
        "b": {"deps": {"a": "a", "c": "c"}},
        "c": {"deps": {}},
        "unrelated": {"deps": {}},
    }
    asserts.equals(env, ["a", "b", "c"], npm_transitive(packages, "a"))
    asserts.equals(env, ["b", "a", "c"], npm_transitive(packages, "b"))
    return unittest.end(env)

library_spec_names_deps_test = unittest.make(_library_spec_names_deps_test_impl)
compile_spec_omits_deps_test = unittest.make(_compile_spec_omits_deps_test_impl)
surface_omits_locations_test = unittest.make(_surface_omits_locations_test_impl)
check_spec_separates_packages_test = unittest.make(_check_spec_separates_packages_test_impl)
bundle_spec_omits_types_test = unittest.make(_bundle_spec_omits_types_test_impl)
plugin_inputs_become_options_test = unittest.make(_plugin_inputs_become_options_test_impl)
logical_path_names_external_files_test = unittest.make(_logical_path_names_external_files_test_impl)
test_platform_follows_env_test = unittest.make(_test_platform_follows_env_test_impl)
npm_transitive_handles_cycles_test = unittest.make(_npm_transitive_handles_cycles_test_impl)

def core_test_suite(name):
    """Declares every test in this file."""
    unittest.suite(
        name,
        library_spec_names_deps_test,
        compile_spec_omits_deps_test,
        surface_omits_locations_test,
        check_spec_separates_packages_test,
        bundle_spec_omits_types_test,
        plugin_inputs_become_options_test,
        logical_path_names_external_files_test,
        test_platform_follows_env_test,
        npm_transitive_handles_cycles_test,
    )
