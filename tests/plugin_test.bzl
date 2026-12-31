"""Load-time tests for the plugin logic in `//starlark:core.bzl`."""

load("//starlark:core.bzl", "MODES", "html_options", "plugin_error", "plugin_tsconfig", "plugin_use", "plugins_error", "virtual_patterns_error")
load(":assert_eq.bzl", "assert_eq")

def check_plugin_helpers():
    """Runs every test in this file."""
    _plugin_error_accepts_valid_plugins()
    _plugin_error_names_invalid_field()
    _virtual_patterns_error_rejects_wildcards_and_paths()
    _plugins_error_accepts_compatible_plugins()
    _plugins_error_rejects_other_scope()
    _plugins_error_rejects_repeated_name()
    _plugins_error_rejects_overlapping_virtual_modules()
    _plugins_error_checks_across_scopes_when_phase_is_none()
    _plugin_use_merges_inputs_into_options()
    _plugin_use_gives_node_to_custom_plugins()
    _plugin_tsconfig_returns_the_one_provided()
    _plugin_tsconfig_rejects_different_options()
    _html_options_leaves_out_unset_entries()

def _plugin(name = "solid", **overrides):
    fields = {
        "plugin_name": name,
        "builtin": False,
        "scope": "lib",
        "modes": MODES,
        "tsconfig": None,
        "virtual_modules": [],
        "runtime_deps": [],
        "tools": {},
        "default_inputs": {},
        "options": {},
    }
    return struct(**(fields | overrides))

def _assert_mentions(error, text):
    if error == None or text not in error:
        fail("expected an error with {}, got {}".format(repr(text), repr(error)))

def _plugin_error_accepts_valid_plugins():
    for plugin in [
        _plugin(),
        _plugin(scope = "bundle", modes = ["production"]),
        _plugin(scope = "both", runtime_deps = ["dep"], virtual_modules = ["virtual:a", "virtual:icons/*"]),
        _plugin(options = {"a": 1}, default_inputs = {"b": "file"}),
    ]:
        assert_eq(None, plugin_error(plugin))

def _plugin_error_names_invalid_field():
    for text, overrides in [
        ("`scope` must be one of lib, bundle, both, got \"library\"", {"scope": "library"}),
        ("`modes` is empty", {"modes": []}),
        ("`modes` must be from development, production, got \"test\"", {"modes": ["production", "test"]}),
        ("`virtual_modules`", {"virtual_modules": ["virtual:*/a"]}),
        ("`virtual_modules`", {"virtual_modules": ["*"]}),
        ("`virtual_modules`", {"virtual_modules": [""]}),
        ("`theme` is in both", {"options": {"theme": "a"}, "default_inputs": {"theme": "file"}}),
        ("`runtime_deps`", {"scope": "bundle", "runtime_deps": ["dep"]}),
        ("`tsconfig`", {"scope": "bundle", "tsconfig": struct(options = {})}),
    ]:
        _assert_mentions(plugin_error(_plugin(**overrides)), text)

def _virtual_patterns_error_rejects_wildcards_and_paths():
    assert_eq(None, virtual_patterns_error("bundle_imports", ["virtual:a", "virtual:msg/*", "@scope/virtual", ".env"]))
    for pattern in ["", "*", "virtual:*/a", "/*", "/abs/path", "./a", "../a", ".*", "..*", "a/../b", "a/.."]:
        _assert_mentions(virtual_patterns_error("bundle_imports", [pattern]), "`bundle_imports`")

def _plugins_error_accepts_compatible_plugins():
    first = _plugin("a", virtual_modules = ["virtual:a", "virtual:icons/*"])
    second = _plugin("b", scope = "both", virtual_modules = ["virtual:ab"])
    assert_eq(None, plugins_error("lib", []))
    assert_eq(None, plugins_error("lib", [first, second]))
    assert_eq(None, plugins_error("bundle", [second]))

def _plugins_error_rejects_other_scope():
    _assert_mentions(plugins_error("lib", [_plugin("html", scope = "bundle")]), "attach it to a `rolldown_bundle` instead")
    _assert_mentions(plugins_error("bundle", [_plugin("solid", scope = "lib")]), "attach it to a `rolldown_lib` instead")

def _plugins_error_rejects_repeated_name():
    assert_eq("two plugins are named `a`", plugins_error("lib", [_plugin("a"), _plugin("b"), _plugin("a", scope = "both")]))

def _plugins_error_rejects_overlapping_virtual_modules():
    for first, second in [
        ("virtual:a", "virtual:a"),
        ("virtual:*", "virtual:a"),
        ("virtual:a", "virtual:*"),
        ("virtual:*", "virtual:icons/*"),
        ("virtual:icons/*", "virtual:*"),
    ]:
        error = plugins_error("lib", [
            _plugin("a", virtual_modules = [first]),
            _plugin("b", virtual_modules = [second]),
        ])
        _assert_mentions(error, "plugins `a` and `b` both provide virtual modules")

def _plugins_error_checks_across_scopes_when_phase_is_none():
    assert_eq(None, plugins_error(None, [_plugin("a", scope = "both")]))
    assert_eq(None, plugins_error(None, [_plugin("a", scope = "lib"), _plugin("b", scope = "bundle")]))
    _assert_mentions(
        plugins_error(None, [_plugin("a", scope = "lib"), _plugin("a", scope = "bundle")]),
        "two plugins are named `a`",
    )
    _assert_mentions(
        plugins_error(None, [
            _plugin("a", scope = "lib", virtual_modules = ["virtual:x"]),
            _plugin("b", scope = "bundle", virtual_modules = ["virtual:*"]),
        ]),
        "plugins `a` and `b` both provide virtual modules",
    )

def _plugin_use_merges_inputs_into_options():
    plugin = _plugin(options = {"title": "App"}, default_inputs = {"template": "app/page.html"})
    assert_eq({"title": "App", "template": "app/page.html"}, plugin_use(plugin, "node")["options"])

def _plugin_use_gives_node_to_custom_plugins():
    assert_eq("node", plugin_use(_plugin(), "node")["node"])
    assert_eq(False, "node" in plugin_use(_plugin(builtin = True), "node"))

def _plugin_tsconfig_returns_the_one_provided():
    tsconfig = struct(options = {"jsx": "preserve"})
    same = struct(options = {"jsx": "preserve"})
    assert_eq((None, None), plugin_tsconfig([_plugin()]))
    assert_eq((tsconfig, None), plugin_tsconfig([_plugin("a"), _plugin("b", tsconfig = tsconfig), _plugin("c", tsconfig = same)]))

def _plugin_tsconfig_rejects_different_options():
    _, error = plugin_tsconfig([
        _plugin("a", tsconfig = struct(options = {"jsx": "preserve"})),
        _plugin("b", tsconfig = struct(options = {"jsx": "react"})),
    ])
    _assert_mentions(error, "plugins `a` and `b` provide different `tsconfig`s")

def _html_options_leaves_out_unset_entries():
    assert_eq({"title": "App", "public_path": "/"}, html_options("App", "/", None))
    assert_eq(["main"], html_options("App", "/", ["main"])["entries"])
