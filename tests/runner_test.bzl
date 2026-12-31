"""Load-time tests for `//rules:runner.bzl`."""

load("//starlark:core.bzl", "render_runner_main")
load("//rules:runner.bzl", "crates_error", "plugin_deps", "runner_deps")
load(":assert_eq.bzl", "assert_eq")

def check_runner_helpers():
    """Runs every test in this file."""
    _crates_error_accepts_valid_crates()
    _crates_error_rejects_unusable_names()
    _crates_error_rejects_name_of_two_crates()
    _runner_deps_drops_linked_crates()
    _runner_deps_drops_repeated_plugins()
    _plugin_deps_drops_linked_crates()
    _render_runner_main_registers_built_in_plugins_first()

def _crates_error_accepts_valid_crates():
    assert_eq(None, crates_error([]))
    assert_eq(None, crates_error([("my_plugin", "app//:a"), ("_helper2", "app//:b")]))
    # Two plugins may come from one crate.
    assert_eq(None, crates_error([("my_plugin", "app//:a"), ("my_plugin", "app//:a")]))

def _crates_error_rejects_unusable_names():
    for name in ["", "_", "type", "gen", "rolldown_plugin_api", "rules_rolldown", "std", "main", "banner_plugin", "html_plugin", "foo-bar", "1bad"]:
        if crates_error([(name, "app//:a")]) == None:
            fail("expected an error for crate name {}".format(repr(name)))

def _crates_error_rejects_name_of_two_crates():
    error = crates_error([("solid", "app//:solid"), ("solid", "other//:solid")])
    assert_eq("app//:solid and other//:solid are both named \"solid\"; set `crate` on one of them", error)

def _runner_deps_drops_linked_crates():
    _drops_every_spelling(runner_deps, ["//runner", "//plugins/banner", "//plugins/html:html"])

def _plugin_deps_drops_linked_crates():
    _drops_every_spelling(plugin_deps, ["//:plugin_sdk", "//plugin_api:plugin_api", "//plugin_api"])
    base = plugin_deps([], "app", "")
    sdk = ":plugin_sdk"
    assert_eq(base, plugin_deps([sdk], "rules_rolldown", ""), sdk)
    assert_eq(base + [sdk], plugin_deps([sdk], "app", ""), "another cell's " + sdk)
    assert_eq(base + [sdk], plugin_deps([sdk], "rules_rolldown", "examples/basic_app"), "another package's " + sdk)

def _drops_every_spelling(deps, linked):
    base = deps([], "app", "")
    for label in linked:
        assert_eq(base, deps(["rules_rolldown" + label], "app", ""), label)
        assert_eq(base, deps(["@rules_rolldown" + label], "app", ""), label)
        assert_eq(base, deps([label], "rules_rolldown", "examples/basic_app"), label)
        assert_eq(base + [label], deps([label], "app", ""), "another cell's " + label)

def _runner_deps_drops_repeated_plugins():
    base = runner_deps([], "app", "")
    assert_eq(base + [":solid"], runner_deps([":solid", "//pkg:solid", "@app//pkg:solid"], "app", "pkg"))
    assert_eq(base + ["@solid//:solid", ":solid"], runner_deps(["@solid//:solid", ":solid"], "app", ""))
    assert_eq(base + ["//solid"], runner_deps(["//solid", "//solid:solid"], "app", ""))

def _render_runner_main_registers_built_in_plugins_first():
    main = render_runner_main(["solid"])
    assert_eq(True, "&[banner_plugin::register, html_plugin::register, solid::register]" in main)
