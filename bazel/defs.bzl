# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Public Bazel rules and providers for `rules-rolldown`."""

load("//bazel:bundle.bzl", _rolldown_bundle = "rolldown_bundle", _rolldown_dev = "rolldown_dev")
load("//bazel:library.bzl", _rolldown_lib = "rolldown_lib", _rolldown_npm_lib = "rolldown_npm_lib")
load(
    "//bazel:plugin.bzl",
    _oxc_plugin = "oxc_plugin",
    _plugin_config = "plugin_config",
    _rolldown_cli = "rolldown_cli",
    _rolldown_plugin = "rolldown_plugin",
)
load(
    "//bazel:providers.bzl",
    _NpmSourceInfo = "NpmSourceInfo",
    _RolldownBundleInfo = "RolldownBundleInfo",
    _RolldownCliInfo = "RolldownCliInfo",
    _RolldownGroupInfo = "RolldownGroupInfo",
    _RolldownLibraryInfo = "RolldownLibraryInfo",
    _RolldownManifestInfo = "RolldownManifestInfo",
    _RolldownPageInfo = "RolldownPageInfo",
    _RolldownPluginInfo = "RolldownPluginInfo",
    _RolldownSourceInfo = "RolldownSourceInfo",
)
load("//bazel:test.bzl", _rolldown_test = "rolldown_test")

NpmSourceInfo = _NpmSourceInfo
RolldownBundleInfo = _RolldownBundleInfo
RolldownCliInfo = _RolldownCliInfo
RolldownGroupInfo = _RolldownGroupInfo
RolldownLibraryInfo = _RolldownLibraryInfo
RolldownManifestInfo = _RolldownManifestInfo
RolldownPageInfo = _RolldownPageInfo
RolldownPluginInfo = _RolldownPluginInfo
RolldownSourceInfo = _RolldownSourceInfo

oxc_plugin = _oxc_plugin
plugin_config = _plugin_config
rolldown_bundle = _rolldown_bundle
rolldown_cli = _rolldown_cli
rolldown_dev = _rolldown_dev
rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_plugin = _rolldown_plugin
rolldown_test = _rolldown_test
