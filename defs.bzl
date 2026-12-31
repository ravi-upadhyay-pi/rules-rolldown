"""Public Weld rules, loaded as `//:defs.bzl`."""

load(
    "//rules:defs.bzl",
    _banner_plugin = "banner_plugin",
    _chunk_group = "chunk_group",
    _code_splitting = "code_splitting",
    _extract_archive = "extract_archive",
    _filenames = "filenames",
    _html_page = "html_page",
    _html_plugin = "html_plugin",
    _minify_options = "minify_options",
    _npm_lock_test = "npm_lock_test",
    _npm_packages = "npm_packages",
    _npm_tarball_files = "npm_tarball_files",
    _rolldown_bundle = "rolldown_bundle",
    _rolldown_lib = "rolldown_lib",
    _rolldown_npm_lib = "rolldown_npm_lib",
    _rolldown_plugin = "rolldown_plugin",
    _rolldown_runner = "rolldown_runner",
    _rolldown_test = "rolldown_test",
    _rolldown_toolchain = "rolldown_toolchain",
    _tsconfig = "tsconfig",
)

banner_plugin = _banner_plugin
chunk_group = _chunk_group
code_splitting = _code_splitting
extract_archive = _extract_archive
filenames = _filenames
html_page = _html_page
html_plugin = _html_plugin
minify_options = _minify_options
npm_lock_test = _npm_lock_test
npm_packages = _npm_packages
npm_tarball_files = _npm_tarball_files
rolldown_bundle = _rolldown_bundle
rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_plugin = _rolldown_plugin
rolldown_runner = _rolldown_runner
rolldown_test = _rolldown_test
rolldown_toolchain = _rolldown_toolchain
tsconfig = _tsconfig
