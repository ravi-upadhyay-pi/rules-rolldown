"""Public Bazel rules."""

load("//bazel:bundle.bzl", _rolldown_bundle = "rolldown_bundle", _rolldown_dev = "rolldown_dev")
load("//bazel:cli.bzl", _rolldown_cli = "rolldown_cli")
load("//bazel:library.bzl", _rolldown_lib = "rolldown_lib")
load("//bazel:npm.bzl", _npm_alias = "npm_alias", _npm_lock_test = "npm_lock_test", _rolldown_npm_lib = "rolldown_npm_lib")
load("//bazel:providers.bzl", _RolldownInfo = "RolldownInfo")
load("//bazel:test.bzl", _rolldown_test = "rolldown_test")
load("//starlark:core.bzl", _plugin = "plugin")

RolldownInfo = _RolldownInfo
npm_alias = _npm_alias
npm_lock_test = _npm_lock_test
plugin = _plugin
rolldown_bundle = _rolldown_bundle
rolldown_cli = _rolldown_cli
rolldown_dev = _rolldown_dev
rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_test = _rolldown_test
