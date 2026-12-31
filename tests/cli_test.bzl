"""Load-time tests for `//buck2:cli.bzl`."""

load("//buck2:cli.bzl", "runner_deps", "validate_plugins")
load(":assert_eq.bzl", "assert_eq")

def check_cli_helpers():
    """Verifies `validate_plugins` accepts valid names and rejects invalid, reserved, or duplicate entries."""
    if validate_plugins({"my_plugin": "a.rs", "_helper2": "b.rs"}) != None:
        fail("expected valid plugins to pass validation")
    for name in ["", "_", "type", "gen", "rolldown_plugin_api", "rules_rolldown", "std", "main", "banner_plugin", "html_plugin", "foo-bar", "1bad"]:
        if validate_plugins({name: "a.rs"}) == None:
            fail("expected validation error for plugin name {}".format(repr(name)))
    if validate_plugins({"first": "dup.rs", "second": "dup.rs"}) == None:
        fail("expected validation error for duplicate plugin source")
    _check_runner_deps()

def _check_runner_deps():
    """Verifies that `runner_deps` drops every name of a linked crate, and keeps other labels as written."""
    base = runner_deps([], "app", "")
    linked = ["//:plugin_sdk", "//plugin_api:plugin_api", "//plugin_api", "//runner", "//plugins/banner", "//plugins/html"]
    for label in linked:
        assert_eq(runner_deps(["rules_rolldown" + label], "app", ""), base, label)
        assert_eq(runner_deps(["@rules_rolldown" + label], "app", ""), base, label)
        assert_eq(runner_deps([label], "rules_rolldown", "examples/basic_app"), base, label)
        assert_eq(runner_deps([label], "app", ""), base + [label], "another cell's " + label)
    sdk = ":plugin_sdk"
    assert_eq(runner_deps([sdk], "rules_rolldown", ""), base, sdk)
    assert_eq(runner_deps([sdk], "app", ""), base + [sdk], "another cell's " + sdk)
    assert_eq(runner_deps([sdk], "rules_rolldown", "examples/basic_app"), base + [sdk], "another package's " + sdk)
    assert_eq(runner_deps([":local", "//pkg:local", "@app//pkg:local"], "app", "pkg"), base + [":local"], "repeated dep")
