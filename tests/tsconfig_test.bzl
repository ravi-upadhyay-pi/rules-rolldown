"""Load-time tests for the `tsconfig` options in `//starlark:core.bzl`."""

load(
    "//starlark:core.bzl",
    "PLATFORMS",
    "check_options",
    "emit_options",
    "merge_tsconfig",
    "tsconfig_error",
)
load(":assert_eq.bzl", "assert_eq")

def check_tsconfig_helpers():
    """Runs every test in this file."""
    _merge_tsconfig_leaves_out_unset_options()
    _merge_tsconfig_child_overrides_parent()
    _tsconfig_error_accepts_valid_options()
    _tsconfig_error_names_invalid_option()
    _options_split_by_what_they_affect()
    _lib_follows_platforms()
    _lib_can_be_set()

def _merge_tsconfig_leaves_out_unset_options():
    assert_eq({}, merge_tsconfig("//:a", {}, {"jsx": None, "strict": None}))
    assert_eq({"strict": False}, merge_tsconfig("//:a", {}, {"jsx": None, "strict": False}))

def _merge_tsconfig_child_overrides_parent():
    parent = {"jsx": "react", "jsx_factory": "h", "strict": True, "lib": ["esnext", "dom"]}
    child = {"jsx": None, "jsx_factory": "create", "strict": False, "lib": ["es2020"], "target": "es2020"}
    expected = {"jsx": "react", "jsx_factory": "create", "strict": False, "lib": ["es2020"], "target": "es2020"}
    assert_eq(expected, merge_tsconfig("//:a", parent, child))

def _tsconfig_error_accepts_valid_options():
    for options in [
        {},
        {"jsx": "react-jsx", "jsx_import_source": "preact"},
        {"jsx": "react-jsxdev"},
        {"jsx": "react", "jsx_factory": "h", "jsx_fragment_factory": "Fragment"},
        {"jsx": "react", "jsx_factory": "React.create_$1"},
        {"jsx": "preserve", "jsx_factory": "h"},
        {"target": "es2015"},
        {"target": "esnext", "lib": ["es2026", "dom.iterable", "webworker", "esnext.disposable"]},
        {"experimental_decorators": True, "emit_decorator_metadata": True},
        {"strict": False, "exact_optional_property_types": False},
    ]:
        assert_eq(None, tsconfig_error(options), repr(options))

def _tsconfig_error_names_invalid_option():
    for name, options in [
        ("jsx", {"jsx": "react-native"}),
        ("target", {"target": "es5"}),
        ("target", {"target": "ES2020"}),
        ("lib", {"lib": ["esnext", "node"]}),
        ("lib", {"lib": []}),
        ("jsx_import_source", {"jsx_import_source": ""}),
        ("jsx_import_source", {"jsx": "react", "jsx_import_source": "preact"}),
        ("jsx_factory", {"jsx": "react", "jsx_factory": "h()"}),
        ("jsx_factory", {"jsx": "react", "jsx_factory": "React."}),
        ("jsx_factory", {"jsx_factory": "h"}),
        ("jsx_fragment_factory", {"jsx": "react", "jsx_fragment_factory": "Fragment"}),
        ("emit_decorator_metadata", {"emit_decorator_metadata": True}),
        ("exact_optional_property_types", {"strict": False, "exact_optional_property_types": True}),
        ("module", {"module": "commonjs"}),
        ("moduleResolution", {"moduleResolution": "node"}),
        ("paths", {"paths": {}}),
        ("types", {"types": []}),
    ]:
        error = tsconfig_error(options)
        if error == None or not error.startswith("`%s`" % name):
            fail("expected an error about `{}` for {}, got {}".format(name, repr(options), repr(error)))

def _options_split_by_what_they_affect():
    tsconfig = {"jsx": "preserve", "strict": False, "erasable_syntax_only": True}
    assert_eq({"jsx": "preserve", "strict": False}, emit_options(tsconfig))
    assert_eq({"lib": ["esnext"], "erasable_syntax_only": True}, check_options(tsconfig, ["node"]))

def _lib_follows_platforms():
    assert_eq(["esnext", "dom", "dom.iterable"], check_options({}, ["browser"])["lib"])
    for platforms in [["node"], ["neutral"], ["browser", "node"], PLATFORMS]:
        assert_eq(["esnext"], check_options({}, platforms)["lib"], repr(platforms))

def _lib_can_be_set():
    tsconfig = {"lib": ["es2022", "webworker"]}
    assert_eq(["es2022", "webworker"], check_options(tsconfig, ["browser"])["lib"])
