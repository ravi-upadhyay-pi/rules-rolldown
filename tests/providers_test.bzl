"""Load-time tests for `//rules:providers.bzl` and `//rules:runner.bzl` plugin validation."""

load("//starlark:output.bzl", "code_splitting", "filenames", "minify_options")
load("//rules:bundle.bzl", "encode_bundle_options")
load("//rules:library.bzl", "library_source_paths", "unique_surfaces")
load("//rules:providers.bzl", "owned_path", "unique_artifact_map")
load("//rules:runner.bzl", "runner_plugins_error")
load(":assert_eq.bzl", "assert_eq")

def check_provider_helpers():
    """Runs every test in this file."""
    _owned_path_scopes_by_repo_and_package()
    _unique_artifact_map_rejects_duplicate_paths()
    _library_source_paths_requires_matching_srcs_artifact()
    _dep_surfaces_dedupes_alias_labels_by_id()
    _encode_bundle_options_rejects_raw_strings()
    _runner_plugins_error_rejects_builtin_and_missing_rust_lib()

def _owned_path_scopes_by_repo_and_package():
    artifact = struct(short_path = "button.tsx")
    repo_a = struct(label = struct(repo = "repo_a", package = "ui"))
    repo_b = struct(label = struct(repo = "repo_b", package = "ui"))
    root_pkg = struct(label = struct(repo = "repo_a", package = ""))
    no_repo = struct(label = struct(package = "ui"))
    assert_eq("repo_a/ui/button.tsx", owned_path(repo_a, artifact))
    assert_eq("repo_b/ui/button.tsx", owned_path(repo_b, artifact))
    assert_eq("repo_a/button.tsx", owned_path(root_pkg, artifact))
    assert_eq("ui/button.tsx", owned_path(no_repo, artifact))

def _runner_plugins_error_rejects_builtin_and_missing_rust_lib():
    custom = struct(plugin_name = "custom", builtin = False, rust_lib = "app//:custom_lib")
    builtin = struct(plugin_name = "html", builtin = True, rust_lib = None)
    unlinked = struct(plugin_name = "ghost", builtin = False, rust_lib = None)
    assert_eq(None, runner_plugins_error([]))
    assert_eq(None, runner_plugins_error([custom]))
    assert_eq(
        "built-in plugin `html` is already in every runner; remove it from `plugins`",
        runner_plugins_error([custom, builtin]),
    )
    assert_eq(
        "plugin `ghost` has no Rust library to link",
        runner_plugins_error([unlinked]),
    )

def _unique_artifact_map_rejects_duplicate_paths():
    mapped, error = unique_artifact_map("//pkg:a", "srcs", [("a.ts", "f1"), ("b.ts", "f2")])
    assert_eq(None, error)
    assert_eq({"a.ts": "f1", "b.ts": "f2"}, mapped)
    dup, dup_error = unique_artifact_map("//pkg:a", "typings", [("a.d.ts", "f1"), ("a.d.ts", "f2")])
    assert_eq(None, dup)
    assert_eq("//pkg:a: duplicate `typings` path \"a.d.ts\"", dup_error)

def _library_source_paths_requires_matching_srcs_artifact():
    src = struct(id = "src", short_path = "a.ts")
    other = struct(id = "gen", short_path = "a.ts")
    srcs = {"pkg/a.ts": src}
    paths, error = library_source_paths("//pkg:a", "exports", srcs, [("pkg/a.ts", src)])
    assert_eq(None, error)
    assert_eq(["pkg/a.ts"], paths)
    missing, missing_error = library_source_paths("//pkg:a", "exports", srcs, [("pkg/b.ts", src)])
    assert_eq(None, missing)
    assert_eq("//pkg:a: `exports` lists \"pkg/b.ts\", which is not in `srcs`", missing_error)
    mismatch, mismatch_error = library_source_paths("//pkg:a", "side_effects", srcs, [("pkg/a.ts", other)])
    assert_eq(None, mismatch)
    assert_eq("//pkg:a: `side_effects` artifact for \"pkg/a.ts\" does not match the artifact in `srcs`", mismatch_error)

def _dep_surfaces_dedupes_alias_labels_by_id():
    surface_a = {"id": "//ui:ui", "name": "@app/ui"}
    surface_b = {"id": "//util:util", "name": ""}
    assert_eq(
        [surface_a, surface_b],
        unique_surfaces([("//ui:ui", surface_a), ("//ui:ui", surface_a), ("//util:util", surface_b)]),
    )

def _encode_bundle_options_rejects_raw_strings():
    encoded, error = encode_bundle_options("app", {
        "minify": minify_options(drop_console = True),
        "code_splitting": code_splitting([]),
        "filenames": filenames(entry = "main.mjs"),
    })
    assert_eq(None, error)
    assert_eq("string", type(encoded["minify"]))
    assert_eq("string", type(encoded["code_splitting"]))
    assert_eq("string", type(encoded["filenames"]))
    bool_encoded, bool_error = encode_bundle_options("app", {"minify": False, "filenames": None})
    assert_eq(None, bool_error)
    assert_eq(False, bool_encoded["minify"])
    for name, value in [
        ("minify", "{\"kind\":\"minify_options\"}"),
        ("minify", "true"),
        ("code_splitting", "{\"kind\":\"code_splitting\"}"),
        ("filenames", "{\"kind\":\"filenames\"}"),
        ("minify", 1),
    ]:
        _, bad_error = encode_bundle_options("app", {name: value})
        if bad_error == None or "`%s` must be" % name not in bad_error:
            fail("expected error for {}={}, got {}".format(name, repr(value), repr(bad_error)))
