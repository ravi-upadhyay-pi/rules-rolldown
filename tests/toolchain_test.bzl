"""Load-time tests for the target-qualification and Node config helpers in `//buck2:toolchain.bzl`."""

load("//buck2:toolchain.bzl", "parse_node_config", "validate_cell_qualified_target")

def _assert_eq(actual, expected, label):
    if actual != expected:
        fail("{}: expected {}, got {}".format(label, repr(expected), repr(actual)))

def check_toolchain_helpers():
    """Verifies `parse_node_config` and `validate_cell_qualified_target` edge cases."""
    _assert_eq(parse_node_config(""), (None, "node"), "empty node config")
    _assert_eq(parse_node_config("node"), (None, "node"), "command name")
    _assert_eq(parse_node_config("/usr/local//bin/node"), (None, "/usr/local//bin/node"), "posix path with doubled slash")
    _assert_eq(parse_node_config("third_party//node:node"), ("third_party//node:node", ""), "cell target")
    _assert_eq(parse_node_config("@third_party//node:node"), ("@third_party//node:node", ""), "at-prefixed cell target")
    for valid in ["root//pkg:target", "@third_party//node:node", "my_app//a/b:c"]:
        _assert_eq(validate_cell_qualified_target("[rolldown] toolchain", valid), None, "valid " + valid)
    for invalid in ["@//pkg:target", "@@foo//pkg:target", " //pkg:target", "my app//pkg:target", "a/b//pkg:target", "://pkg:target", ":local", "//pkg:target", "root//", "foo\tbar//a:b"]:
        if validate_cell_qualified_target("[rolldown] toolchain", invalid) == None:
            fail("expected validation error for {}".format(repr(invalid)))
