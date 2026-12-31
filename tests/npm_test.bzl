"""Load-time tests for the label and argument helpers in `//rules:npm.bzl`."""

load("//rules:npm.bzl", "dep_id", "npm_directory_files", "npm_target_name", "package_label", "validate_npm_lib")
load(":assert_eq.bzl", "assert_eq")

def check_npm_helpers():
    """Runs every test in this file."""
    _dep_id_matches_label_id()
    _npm_target_name_sanitizes_slashes()
    _package_label_expands_short_labels()
    _validate_npm_lib_rejects_mixed_arguments()
    _npm_directory_files_rejects_bad_prefixes_and_collisions()

def _dep_id_matches_label_id():
    root_owner = "//npm/a:a_package"
    assert_eq(dep_id(root_owner, "//npm/b:b_package"), "//npm/b:b_package")
    assert_eq(dep_id(root_owner, "@other//npm/b:b_package"), "@other//npm/b:b_package")
    assert_eq(dep_id(root_owner, "other//npm/b:b_package"), "@other//npm/b:b_package")
    owner = "app//npm/a:a_package"
    assert_eq(dep_id(owner, "//npm/b:b_package"), "app//npm/b:b_package")
    assert_eq(dep_id(owner, "other//npm/b:b_package"), "other//npm/b:b_package")
    assert_eq(dep_id(owner, "@other//npm/b:b_package"), "other//npm/b:b_package")
    at_owner = "@app//npm/a:a_package"
    assert_eq(dep_id(at_owner, "//npm/b:b_package"), "@app//npm/b:b_package")
    assert_eq(dep_id(at_owner, "@other//npm/b:b_package"), "@other//npm/b:b_package")
    assert_eq(dep_id(at_owner, "other//npm/b:b_package"), "@other//npm/b:b_package")

def _npm_target_name_sanitizes_slashes():
    assert_eq(npm_target_name("react"), "react")
    assert_eq(npm_target_name("@types/node"), "@types__node")
    assert_eq(npm_target_name("@types/node@26.6.12"), "@types__node@26.6.12")
    assert_eq(npm_target_name("registry/clock-1.2.0.tgz"), "registry__clock-1.2.0.tgz")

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

def _npm_directory_files_rejects_bad_prefixes_and_collisions():
    manifest = "manifest-artifact"
    index = "index-artifact"
    other = "other-artifact"
    files, error = npm_directory_files(
        "//pkg:greeting",
        "third_party/greeting/package.json",
        manifest,
        [("third_party/greeting/package.json", manifest), ("third_party/greeting/src/index.ts", index)],
    )
    assert_eq(None, error)
    assert_eq({"package.json": manifest, "src/index.ts": index}, files)
    root_files, root_error = npm_directory_files("//pkg:root", "package.json", manifest, [("index.ts", index)])
    assert_eq(None, root_error)
    assert_eq({"package.json": manifest, "index.ts": index}, root_files)
    for text, manifest_path, srcs in [
        ("must be named `package.json`", "third_party/my_package.json", []),
        ("outside package directory", "third_party/greeting/package.json", [("other/index.ts", index)]),
        ("duplicate package file", "third_party/greeting/package.json", [("third_party/greeting/src/index.ts", index), ("third_party/greeting/src/index.ts", other)]),
        ("duplicate package file", "third_party/greeting/package.json", [("third_party/greeting/package.json", manifest), ("third_party/greeting/package.json", manifest)]),
        ("collides with `package_json`", "third_party/greeting/package.json", [("third_party/greeting/package.json", other)]),
    ]:
        _, actual = npm_directory_files("//pkg:a", manifest_path, manifest, srcs)
        if actual == None or text not in actual:
            fail("expected {} in {}".format(repr(text), repr(actual)))
