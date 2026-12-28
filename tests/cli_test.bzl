"""Load-time tests for plugin validation in `//buck2:cli.bzl`."""

load("//buck2:cli.bzl", "validate_plugins")

def check_cli_helpers():
    """Verifies `validate_plugins` accepts valid names and rejects invalid, reserved, or duplicate entries."""
    if validate_plugins({"my_plugin": "a.rs", "_helper2": "b.rs"}) != None:
        fail("expected valid plugins to pass validation")
    for name in ["", "_", "type", "gen", "rules_rolldown", "std", "main", "banner_plugin", "html_plugin", "foo-bar", "1bad"]:
        if validate_plugins({name: "a.rs"}) == None:
            fail("expected validation error for plugin name {}".format(repr(name)))
    if validate_plugins({"first": "dup.rs", "second": "dup.rs"}) == None:
        fail("expected validation error for duplicate plugin source")
