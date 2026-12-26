#!/usr/bin/env python3
# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Verifies `starlark/*.bzl` purity and syntax across Bazel and Buck2 adapters."""

from __future__ import annotations

import ast
import unittest
from pathlib import Path

STARLARK_CORE_FILES = [
    Path("starlark/exports.bzl"),
    Path("starlark/graph.bzl"),
    Path("starlark/manifest.bzl"),
    Path("starlark/test_policy.bzl"),
    Path("starlark/validation.bzl"),
]

BAZEL_ADAPTER_FILES = [
    Path("bazel/bundle.bzl"),
    Path("bazel/check.bzl"),
    Path("bazel/defs.bzl"),
    Path("bazel/library.bzl"),
    Path("bazel/plugin.bzl"),
    Path("bazel/providers.bzl"),
    Path("bazel/test.bzl"),
]

BUCK2_ADAPTER_FILES = [
    Path("buck2/bundle.bzl"),
    Path("buck2/defs.bzl"),
    Path("buck2/library.bzl"),
    Path("buck2/plugin.bzl"),
    Path("buck2/providers.bzl"),
    Path("buck2/test.bzl"),
    Path("defs.bzl"),
]

FORBIDDEN_CORE_GLOBALS = frozenset({
    "DefaultInfo",
    "ExternalRunnerTestInfo",
    "Label",
    "OutputGroupInfo",
    "RunInfo",
    "attr",
    "attrs",
    "cmd_args",
    "depset",
    "json",
    "module_extension",
    "native",
    "platform_common",
    "provider",
    "repository_rule",
    "rule",
    "struct",
    "tag_class",
    "transitive_set",
})


def load_sources(tree: ast.AST) -> list[str]:
    sources: list[str] = []
    for node in ast.walk(tree):
        if (
            isinstance(node, ast.Call)
            and isinstance(node.func, ast.Name)
            and node.func.id == "load"
            and node.args
            and isinstance(node.args[0], ast.Constant)
            and isinstance(node.args[0].value, str)
        ):
            sources.append(node.args[0].value)
    return sources


class StarlarkArchitectureTest(unittest.TestCase):
    def test_starlark_core_has_zero_build_system_globals(self) -> None:
        for path in STARLARK_CORE_FILES:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            used_names = {
                node.id
                for node in ast.walk(tree)
                if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load)
            }
            leaked = sorted(used_names & FORBIDDEN_CORE_GLOBALS)
            self.assertEqual(leaked, [], f"{path} referenced build-system globals: {leaked}")
            for src in load_sources(tree):
                self.assertTrue(
                    src.startswith((":", "//starlark:")),
                    f"{path} must only load from starlark/, got {src!r}",
                )

    def test_bazel_and_buck2_adapters_parse_and_reuse_starlark_core(self) -> None:
        core_reusing_bazel = 0
        for path in BAZEL_ADAPTER_FILES:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            if any(src.startswith("//starlark:") for src in load_sources(tree)):
                core_reusing_bazel += 1
        self.assertGreaterEqual(core_reusing_bazel, 5)

        core_reusing_buck2 = 0
        for path in BUCK2_ADAPTER_FILES:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            if any(src.startswith("//starlark:") for src in load_sources(tree)):
                core_reusing_buck2 += 1
        self.assertGreaterEqual(core_reusing_buck2, 4)


if __name__ == "__main__":
    unittest.main()
