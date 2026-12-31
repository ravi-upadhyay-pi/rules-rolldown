"""Public Buck2 rules."""

load("//buck2:bundle.bzl", _rolldown_bundle = "rolldown_bundle", _rolldown_dev = "rolldown_dev", _rolldown_test = "rolldown_test")
load("//buck2:cli.bzl", _rolldown_cli = "rolldown_cli")
load("//buck2:library.bzl", _rolldown_lib = "rolldown_lib")
load("//buck2:npm.bzl", _npm_lock_test = "npm_lock_test", _npm_packages = "npm_packages", _npm_tarball_files = "npm_tarball_files", _rolldown_npm_lib = "rolldown_npm_lib")
load("//buck2:toolchain.bzl", _rolldown_toolchain = "rolldown_toolchain")
load("//buck2:tsconfig.bzl", _tsconfig = "tsconfig")
load("//starlark:core.bzl", _plugin = "plugin")

npm_lock_test = _npm_lock_test
npm_packages = _npm_packages
npm_tarball_files = _npm_tarball_files
plugin = _plugin
rolldown_bundle = _rolldown_bundle
rolldown_cli = _rolldown_cli
rolldown_dev = _rolldown_dev
rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_test = _rolldown_test
rolldown_toolchain = _rolldown_toolchain
tsconfig = _tsconfig
