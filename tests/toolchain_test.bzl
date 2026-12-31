"""Load-time tests for the target-qualification and Node config helpers in `//rules:toolchain.bzl`."""

load("//rules:toolchain.bzl", "parse_node_config", "validate_repo_qualified_target")
load(":assert_eq.bzl", "assert_eq")

def check_toolchain_helpers():
    """Verifies `parse_node_config` and `validate_repo_qualified_target` edge cases."""
    assert_eq(parse_node_config(""), (None, "node"), "empty node config")
    assert_eq(parse_node_config("node"), (None, "node"), "command name")
    assert_eq(parse_node_config("/usr/local//bin/node"), (None, "/usr/local//bin/node"), "posix path with doubled slash")
    assert_eq(parse_node_config("@third_party//node:node"), ("@third_party//node:node", ""), "repo target")
    for valid in ["@root//pkg:target", "@third_party//node:node", "@my_app//a/b:c"]:
        assert_eq(validate_repo_qualified_target("config[\"rolldown\"][\"toolchain\"]", valid), None, "valid " + valid)
    for invalid in ["root//pkg:target", "third_party//node:node", "@//pkg:target", "@@foo//pkg:target", "@ //pkg:target", "@my app//pkg:target", "@a/b//pkg:target", "@://pkg:target", ":local", "//pkg:target", "@root//", "@foo\tbar//a:b"]:
        if validate_repo_qualified_target("config[\"rolldown\"][\"toolchain\"]", invalid) == None:
            fail("expected validation error for {}".format(repr(invalid)))
