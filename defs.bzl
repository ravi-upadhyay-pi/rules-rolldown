"""Public Buck2 rules, loaded as `//:defs.bzl`."""

load(
    "//buck2:defs.bzl",
    _npm_lock_test = "npm_lock_test",
    _npm_packages = "npm_packages",
    _npm_tarball_files = "npm_tarball_files",
    _plugin = "plugin",
    _rolldown_bundle = "rolldown_bundle",
    _rolldown_cli = "rolldown_cli",
    _rolldown_dev = "rolldown_dev",
    _rolldown_lib = "rolldown_lib",
    _rolldown_npm_lib = "rolldown_npm_lib",
    _rolldown_test = "rolldown_test",
    _rolldown_toolchain = "rolldown_toolchain",
    _tsconfig = "tsconfig",
)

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
