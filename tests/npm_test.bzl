"""Load-time tests for the label and argument helpers in `//buck2:npm.bzl`."""

load("//buck2:npm.bzl", "dep_id", "package_label", "validate_npm_lib")
load(":assert_eq.bzl", "assert_eq")

def check_npm_helpers():
    """Runs every test in this file."""
    _dep_id_matches_label_id()
    _package_label_expands_short_labels()
    _validate_npm_lib_rejects_mixed_arguments()

def _dep_id_matches_label_id():
    owner = "app//npm/a:a_package"
    assert_eq(dep_id(owner, "//npm/b:b_package"), "app//npm/b:b_package")
    assert_eq(dep_id(owner, "other//npm/b:b_package"), "other//npm/b:b_package")
    assert_eq(dep_id(owner, "@other//npm/b:b_package"), "other//npm/b:b_package")

def _package_label_expands_short_labels():
    assert_eq(package_label("//npm/b/1.0.0:b"), "//npm/b/1.0.0:b_package")
    assert_eq(package_label("@other//npm/b"), "@other//npm/b:b_package")
    assert_eq(package_label("other//b"), "other//b:b_package")
    assert_eq(package_label(":b"), "//tests:b_package")
    assert_eq(
        package_label(":foo@https_//example.com/foo.tgz"),
        "//tests:foo@https_//example.com/foo.tgz_package",
    )

def _validate_npm_lib_rejects_mixed_arguments():
    directory = {"package_json": "package.json", "srcs": []}
    assert_eq(validate_npm_lib(":archive", {"b": ":b"}, [":c"], {"package_name": "a"}), None)
    assert_eq(validate_npm_lib(":archive", [], [], {}), None)
    assert_eq(validate_npm_lib(None, [":b"], [], directory), None)
    for src, deps, transitive, attributes in [
        (":archive", {}, [], directory),
        (":archive", [":b"], [], {}),
        (None, [], [], {"srcs": []}),
        (None, {"b": ":b"}, [], directory),
        (None, [], [":c"], directory),
    ]:
        if validate_npm_lib(src, deps, transitive, attributes) == None:
            fail("expected an error for {}".format(repr((src, deps, transitive, attributes))))
