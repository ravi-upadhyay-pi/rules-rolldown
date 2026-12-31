"""Load-time tests for the output options in `//starlark:output.bzl`."""

load(
    "//starlark:output.bzl",
    "chunk_group",
    "code_splitting",
    "dev_plugins",
    "entry_outputs",
    "filenames",
    "html_error",
    "html_options",
    "html_page",
    "minify_options",
    "output_error",
    "output_fields",
    "static_files_error",
)
load(":assert_eq.bzl", "assert_eq")

def check_output_helpers():
    """Runs every test in this file."""
    _output_error_accepts_valid_options()
    _output_error_explains_invalid_options()
    _static_files_error_validates_output_paths()
    _output_fields_follow_mode_and_platform()
    _output_fields_keep_explicit_values()
    _output_fields_lower_typed_options()
    _entry_outputs_follow_templates()
    _entry_outputs_include_styles()
    _html_error_explains_invalid_pages()
    _html_options_leave_out_unset_entries()
    _dev_plugins_add_missing_page()
    _dev_plugins_serve_from_public_path()

def _options(**overrides):
    options = {
        "code_splitting": None,
        "entries": ["app"],
        "entry_exports": None,
        "filenames": None,
        "format": "esm",
        "keep_names": None,
        "minify": None,
        "mode": "production",
        "platform": "browser",
        "single_file": False,
        "sourcemap": False,
    }
    # The rules pass typed options through JSON.
    return options | {
        name: json.decode(json.encode(value)) if type(value) == "struct" else value
        for name, value in overrides.items()
    }

def _output_error_accepts_valid_options():
    vendor = chunk_group("vendor", packages = ["react"], max_size = 10)
    for overrides in [
        {},
        {"sourcemap": "file"},
        {"minify": True, "sourcemap": True, "entries": ["app", "admin/app"]},
        {"minify": minify_options(drop_console = True), "sourcemap": "hidden"},
        {"code_splitting": code_splitting([vendor], min_size = 5)},
        {"filenames": filenames(entry = "js/[name].[hash:8].js", chunk = "[hash].mjs", asset = "[name]-[hash][extname]")},
        {"filenames": filenames(entry = "main.mjs")},
        {"single_file": True, "filenames": filenames(asset = "[name].[ext]")},
    ]:
        assert_eq(None, output_error(**_options(**overrides)), repr(overrides))

def _output_error_explains_invalid_options():
    a = chunk_group("a")
    for text, overrides in [
        ("`minify` needs `minify_options(...)`, got `filenames(...)`", {"minify": filenames()}),
        ("`minify` must be a bool or `minify_options(...)`, got string", {"minify": "{\"kind\":\"minify_options\"}"}),
        ("`minify` needs `minify_options(...)`, got {}", {"minify": struct()}),
        ("`code_splitting` must be `code_splitting(...)`, got string", {"code_splitting": "{}"}),
        ("`filenames` must be `filenames(...)`, got string", {"filenames": "{}"}),
        ("static file path \"./\"", {"static_files": {"./": "public"}}),
        ("`legal_comments = False` has no effect with `whitespace = False`", {"minify": minify_options(legal_comments = False, whitespace = False)}),
        ("`drop_console = True` has no effect with `compress = False`", {"minify": minify_options(drop_console = True, compress = False)}),
        ("`sourcemap` must be", {"sourcemap": "external"}),
        ("entry name \"../app\"", {"entries": ["../app"]}),
        ("entry name \"/app\"", {"entries": ["/app"]}),
        ("`single_file` puts all code in one file, but there are 2 entries", {"single_file": True, "entries": ["a", "b"]}),
        ("`format = \"iife\"` puts all code in one file, but", {"format": "iife", "entries": ["a", "b"]}),
        ("so `code_splitting` has no effect", {"single_file": True, "code_splitting": code_splitting([a])}),
        ("so `filenames(chunk = ...)` has no effect", {"single_file": True, "filenames": filenames(chunk = "[hash].mjs")}),
        ("`code_splitting` has no `groups`", {"code_splitting": code_splitting([])}),
        ("`groups` must contain `chunk_group(...)`", {"code_splitting": code_splitting([filenames()])}),
        ("two chunk groups are called \"a\"", {"code_splitting": code_splitting([a, a])}),
        ("chunk group name \"\"", {"code_splitting": code_splitting([chunk_group("")])}),
        ("needs `entries_aware`", {"code_splitting": code_splitting([chunk_group("a", entries_aware_merge_threshold = 1)])}),
        ("`min_size` is negative", {"code_splitting": code_splitting([a], min_size = -1)}),
        ("`min_module_size` is larger", {"code_splitting": code_splitting([chunk_group("a", min_module_size = 2, max_module_size = 1)])}),
        ("is not a path inside the output", {"filenames": filenames(asset = "../[name]")}),
        ("`[ext]` is not one of `[name]`, `[hash]`", {"filenames": filenames(entry = "[name].[ext]")}),
        ("`[hash:x]` is not one of", {"filenames": filenames(asset = "[hash:x]")}),
        ("must end with `.js`", {"filenames": filenames(chunk = "[hash]")}),
        ("gives every file the same name", {"filenames": filenames(chunk = "chunk.mjs")}),
        ("must end with `.css`", {"filenames": filenames(stylesheet = "[name]")}),
        ("needs `[hash]`", {"filenames": filenames(stylesheet_chunk = "[name].css")}),
        ("gives every file the same name", {"entries": ["a", "b"], "filenames": filenames(stylesheet = "main.css")}),
        ("gives every file the same name", {"entries": ["a", "b"], "filenames": filenames(entry = "main.mjs")}),
    ]:
        error = output_error(**_options(**overrides))
        if error == None or text not in error:
            fail("expected an error with {}, got {}".format(repr(text), repr(error)))

def _static_files_error_validates_output_paths():
    assert_eq(None, static_files_error({}))
    assert_eq(None, static_files_error({".": "public", "add.wasm": "add.wasm", "img/pixel.webp": "img/pixel.webp"}))
    for path in ["", "./", "./foo", "../foo", "/foo", "a//b", "a/./b", "a\\b", "foo/", ".."]:
        error = static_files_error({path: "src"})
        if error == None or "must be `.` or a path inside the output" not in error:
            fail("expected static_files_error for {}, got {}".format(repr(path), repr(error)))

def _output_fields_follow_mode_and_platform():
    for mode, platform, minify, keep_names, drop_entry_exports in [
        ("production", "browser", True, False, True),
        ("development", "browser", False, False, True),
        ("production", "node", True, True, False),
        ("production", "neutral", True, False, False),
    ]:
        fields = output_fields(**_options(mode = mode, platform = platform))
        assert_eq(minify, fields["minify"], mode)
        assert_eq(keep_names, fields["keep_names"], platform)
        assert_eq(drop_entry_exports, fields["drop_entry_exports"], platform)

def _output_fields_keep_explicit_values():
    fields = output_fields(**_options(minify = False, keep_names = True, entry_exports = True, sourcemap = "inline"))
    assert_eq(False, fields["minify"])
    assert_eq(True, fields["keep_names"])
    assert_eq(False, fields["drop_entry_exports"])
    assert_eq("inline", fields["sourcemap"])

def _output_fields_lower_typed_options():
    fields = output_fields(**_options(
        minify = minify_options(mangle = False),
        code_splitting = code_splitting([chunk_group("vendor", packages = ["react"])], min_size = 5),
        filenames = filenames(asset = "[name][extname]"),
        sourcemap = True,
    ))
    assert_eq(False, fields["minify"]["mangle"])
    assert_eq({"groups": [{"name": "vendor", "packages": ["react"], "files": []}], "min_size": 5}, fields["code_splitting"])
    assert_eq({"asset": "[name][extname]"}, fields["filenames"])
    assert_eq("file", fields["sourcemap"])
    assert_eq("file", output_fields(**_options(sourcemap = "file"))["sourcemap"])

def _entry_outputs_follow_templates():
    template = {"entry": "js/[name].js", "stylesheet": None}
    assert_eq(["app.mjs"], entry_outputs("esm", ["app"], None, False))
    assert_eq(["a.cjs", "b.cjs"], entry_outputs("cjs", ["a", "b"], None, "inline"))
    assert_eq(["app.js", "app.js.map"], entry_outputs("iife", ["app"], None, "file"))
    assert_eq(["js/app.js", "js/app.js.map", "index.html"], entry_outputs("esm", ["app"], template, True, pages = ["index.html"]))
    assert_eq([], entry_outputs("esm", ["app"], {"entry": "[name]-[hash:6].mjs", "stylesheet": None}, True))

def _entry_outputs_include_styles():
    hashed = {"entry": None, "stylesheet": "[name]-[hash].css"}
    assert_eq(["a.mjs", "b.mjs", "a.css", "b.css"], entry_outputs("esm", ["a", "b"], None, False, stable_stylesheets = True))
    assert_eq(["a.mjs"], entry_outputs("esm", ["a"], None, False))
    assert_eq(["a.mjs"], entry_outputs("esm", ["a"], hashed, False, stable_stylesheets = True))

def _html_error_explains_invalid_pages():
    assert_eq(None, html_error({"index.html": html_page(), "admin/index.html": html_page(entries = ["admin"])}))
    for text, pages in [
        ("`pages` is empty", {}),
        ("\"/index.html\" is not a path", {"/index.html": html_page()}),
        ("\"index\" is not a path", {"index": html_page()}),
        ("\"index.html\" needs `html_page(...)`", {"index.html": ["app"]}),
        ("\"index.html\" has no `entries`", {"index.html": html_page(entries = [])}),
    ]:
        error = html_error(pages)
        if error == None or text not in error:
            fail("expected an error with {}, got {}".format(repr(text), repr(error)))

def _html_options_leave_out_unset_entries():
    options = html_options("/", {"index.html": html_page(), "admin.html": html_page("Admin", ["admin"])})
    assert_eq({"title": "App"}, options["pages"]["index.html"])
    assert_eq({"title": "Admin", "entries": ["admin"]}, options["pages"]["admin.html"])

def _dev_plugins_add_missing_page():
    banner = {"name": "banner"}
    uses, base = dev_plugins([banner], "//:app", {"game.wasm": "game.wasm"})
    assert_eq("/", base)
    assert_eq(["banner", "html"], [use["name"] for use in uses])
    assert_eq({"title": "//:app"}, uses[1]["options"]["pages"]["index.html"])
    for own_page in ["index.html", "."]:
        assert_eq(([banner], "/"), dev_plugins([banner], "//:app", {own_page: "public"}))

def _dev_plugins_serve_from_public_path():
    for public_path, served_path, base in [
        ("/", "/", "/"),
        ("./", "./", "/"),
        ("/static", "/static", "/static/"),
        ("/static/", "/static/", "/static/"),
        ("https://cdn.example/app/", "/", "/"),
        ("//cdn.example/app/", "/", "/"),
    ]:
        html = {"name": "html", "options": html_options(public_path, {"index.html": html_page()})}
        uses, actual_base = dev_plugins([html], "//:app", {})
        assert_eq((served_path, base), (uses[0]["options"]["public_path"], actual_base))
