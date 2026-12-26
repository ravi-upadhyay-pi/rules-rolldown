# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Root Buck2 entrypoint re-exporting `//buck2:defs.bzl`."""

load(
    "//buck2:defs.bzl",
    _oxc_plugin = "oxc_plugin",
    _plugin_config = "plugin_config",
    _rolldown_bundle = "rolldown_bundle",
    _rolldown_cli = "rolldown_cli",
    _rolldown_dev = "rolldown_dev",
    _rolldown_lib = "rolldown_lib",
    _rolldown_npm_lib = "rolldown_npm_lib",
    _rolldown_plugin = "rolldown_plugin",
    _rolldown_test = "rolldown_test",
)

oxc_plugin = _oxc_plugin
plugin_config = _plugin_config
rolldown_bundle = _rolldown_bundle
rolldown_cli = _rolldown_cli
rolldown_dev = _rolldown_dev
rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_plugin = _rolldown_plugin
rolldown_test = _rolldown_test
