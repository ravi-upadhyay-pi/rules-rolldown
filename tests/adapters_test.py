"""Checks that the Starlark core is portable and that both adapters offer the same rules."""

import ast
import pathlib
import sys
import unittest

FILES = {path: ast.parse(pathlib.Path(path).read_text()) for path in sys.argv[1:]}
BUILD_SYSTEM_NAMES = {
    "Label", "actions", "analysis_test", "attr", "attrs", "cmd_args", "depset", "json",
    "module_extension", "native", "provider", "read_config", "repository_rule", "rule",
    "transitive_set",
}
# Buck2 loads lockfiles directly, resolves its runner via a repo-level toolchain, and needs no
# separate lockfile freshness test.
ONLY_IN_ONE_ADAPTER = {
    "RolldownInfo", "npm_lock_test", "npm_packages", "npm_tarball_files", "rolldown_toolchain",
}


def assigned_names(path):
    return {
        target.id
        for node in FILES[path].body
        if isinstance(node, ast.Assign)
        for target in node.targets
    }


def rule_attributes(directory):
    """Public attribute names of every rule in an adapter, by rule name."""
    rules = {}
    for path, tree in FILES.items():
        if not path.startswith(directory):
            continue
        shared = {
            node.targets[0].id: node.value
            for node in tree.body
            if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name)
        }
        for name, value in shared.items():
            if isinstance(value, ast.Call) and getattr(value.func, "id", "") == "rule":
                attributes = next(k.value for k in value.keywords if k.arg == "attrs")
                keys = {
                    key.value
                    for part in expand(attributes, shared)
                    for key in part.keys
                }
                rules[name] = {key for key in keys if not key.startswith("_")}
    return rules


def expand(node, shared):
    """Dict literals behind `A | {...}`, following names defined in the same file."""
    if isinstance(node, ast.BinOp):
        return expand(node.left, shared) + expand(node.right, shared)
    if isinstance(node, ast.Name):
        return expand(shared[node.id], shared) if node.id in shared else []
    return [node]


class AdaptersTest(unittest.TestCase):
    def test_core_uses_no_build_system_names(self):
        for path, tree in FILES.items():
            if not path.startswith("starlark/"):
                continue
            names = {node.id for node in ast.walk(tree) if isinstance(node, ast.Name)}
            loads = [
                node.args[0].value
                for node in ast.walk(tree)
                if isinstance(node, ast.Call) and getattr(node.func, "id", "") == "load"
            ]
            self.assertEqual(names & BUILD_SYSTEM_NAMES, set(), path)
            self.assertTrue(all(load.startswith("//starlark:") for load in loads), path)

    def test_adapters_export_same_rules(self):
        bazel = assigned_names("bazel/defs.bzl") - ONLY_IN_ONE_ADAPTER
        buck2 = assigned_names("defs.bzl") - ONLY_IN_ONE_ADAPTER
        self.assertEqual(bazel, buck2)

    def test_adapters_accept_same_attributes(self):
        bazel = rule_attributes("bazel/")
        buck2 = rule_attributes("buck2/")
        bazel["_rolldown_lib"] -= {"declares_side_effects", "typechecker"}
        # Buck2 resolves the runner through a repo-level `rolldown_toolchain` instead of per-target `cli`.
        for name in ["_rolldown_lib", "_rolldown_bundle", "_rolldown_dev", "_rolldown_test"]:
            bazel[name] -= {"cli"}
        for name in [
            "_rolldown_lib", "_rolldown_bundle", "_rolldown_dev", "_rolldown_test",
            "_npm_directory", "npm_alias",
        ]:
            with self.subTest(name):
                self.assertEqual(bazel[name], buck2[name])


if __name__ == "__main__":
    unittest.main(argv=sys.argv[:1])
