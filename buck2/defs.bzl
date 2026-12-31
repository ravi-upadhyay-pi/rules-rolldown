"""Public Buck2 rules."""

load("//buck2:bundle.bzl", _rolldown_bundle = "rolldown_bundle", _rolldown_dev = "rolldown_dev", _rolldown_test = "rolldown_test")
load("//buck2:library.bzl", _rolldown_lib = "rolldown_lib")
load("//buck2:npm.bzl", _npm_lock_test = "npm_lock_test", _npm_packages = "npm_packages", _npm_tarball_files = "npm_tarball_files", _rolldown_npm_lib = "rolldown_npm_lib")
load("//buck2:plugin.bzl", _banner_plugin = "banner_plugin", _html_plugin = "html_plugin", _rolldown_plugin = "rolldown_plugin")
load("//buck2:runner.bzl", _rolldown_runner = "rolldown_runner")
load("//buck2:toolchain.bzl", _rolldown_toolchain = "rolldown_toolchain")
load("//buck2:tsconfig.bzl", _tsconfig = "tsconfig")
load("//starlark:output.bzl", _chunk_group = "chunk_group", _code_splitting = "code_splitting", _filenames = "filenames", _html_page = "html_page", _minify_options = "minify_options")

banner_plugin = _banner_plugin
chunk_group = _chunk_group
code_splitting = _code_splitting
filenames = _filenames
html_page = _html_page
html_plugin = _html_plugin
minify_options = _minify_options
npm_lock_test = _npm_lock_test
npm_packages = _npm_packages
npm_tarball_files = _npm_tarball_files
rolldown_bundle = _rolldown_bundle
rolldown_dev = _rolldown_dev
rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_plugin = _rolldown_plugin
rolldown_runner = _rolldown_runner
rolldown_test = _rolldown_test
rolldown_toolchain = _rolldown_toolchain
tsconfig = _tsconfig
