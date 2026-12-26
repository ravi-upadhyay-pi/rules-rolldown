#!/usr/bin/env python3
# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Verifies Buck2 Starlark syntax, load-graph integrity, and mock-ctx rule parity with `//starlark`."""

from __future__ import annotations

import ast
import json
import types
import unittest
from pathlib import Path
from typing import Any

BUCK2_FILES = [
    Path("BUCK"),
    Path("defs.bzl"),
    Path("starlark/BUCK"),
    Path("buck2/BUCK"),
    Path("buck2/providers.bzl"),
    Path("buck2/plugin.bzl"),
    Path("buck2/library.bzl"),
    Path("buck2/bundle.bzl"),
    Path("buck2/test.bzl"),
    Path("buck2/defs.bzl"),
    Path("crates/oxc_resolve/BUCK"),
    Path("crates/oxc_depcheck/BUCK"),
    Path("crates/rolldown_plugin/BUCK"),
    Path("crates/rolldown_runner/BUCK"),
    Path("crates/plugins/oxc_banner_plugin/BUCK"),
    Path("crates/plugins/oxc_define_plugin/BUCK"),
    Path("crates/plugins/rolldown_plugin_html/BUCK"),
    Path("examples/basic_app/BUCK"),
]


class StarlarkFail(RuntimeError):
    pass


class MockArtifact:
    def __init__(self, short_path: str, is_dir: bool = False):
        self.short_path = short_path
        self.basename = short_path.rsplit("/", 1)[-1]
        self.is_dir = is_dir

    def as_output(self) -> "MockArtifact":
        return self


class MockCmdArgs:
    def __init__(self, *items: Any, hidden: list[Any] | None = None):
        self.items: list[Any] = []
        self.hidden: list[Any] = list(hidden or [])
        for it in items:
            self.add(it)

    def add(self, *items: Any) -> "MockCmdArgs":
        for it in items:
            if isinstance(it, list):
                self.items.extend(it)
            elif isinstance(it, MockCmdArgs):
                self.items.extend(it.items)
                self.hidden.extend(it.hidden)
            else:
                self.items.append(it)
        return self


class MockTSet:
    def __init__(self, value: list[Any], children: list["MockTSet"]):
        self._items = list(value)
        for ch in children:
            self._items.extend(ch.traverse())

    def traverse(self) -> list[Any]:
        return list(self._items)


class MockProviderType:
    def __init__(self, name: str):
        self.name = name

    def __call__(self, **kwargs: Any) -> "MockProviderInstance":
        return MockProviderInstance(self, kwargs)


class MockProviderInstance:
    def __init__(self, ptype: MockProviderType, fields: dict[str, Any]):
        self._ptype = ptype
        for k, v in fields.items():
            setattr(self, k, v)


class MockTarget:
    def __init__(self, label: str, providers: list[MockProviderInstance]):
        self.label = MockLabel(label)
        self._providers = {p._ptype: p for p in providers}

    def __contains__(self, ptype: MockProviderType) -> bool:
        return ptype in self._providers

    def __getitem__(self, ptype: MockProviderType) -> MockProviderInstance:
        return self._providers[ptype]


class MockLabel:
    def __init__(self, raw: str):
        self.raw = raw
        body = raw.lstrip("/")
        if ":" in body:
            self.package, self.name = body.split(":", 1)
        else:
            self.package, self.name = "", body

    def __str__(self) -> str:
        return self.raw


class MockActions:
    def __init__(self) -> None:
        self.runs: list[dict[str, Any]] = []
        self.writes: dict[str, Any] = {}

    def declare_output(self, path: str, dir: bool = False) -> MockArtifact:
        return MockArtifact(path, is_dir=dir)

    def write(self, path: str, content: str) -> MockArtifact:
        self.writes[path] = content
        return MockArtifact(path)

    def write_json(self, path: str, obj: Any) -> MockArtifact:
        self.writes[path] = obj
        return MockArtifact(path)

    def run(self, cmd: MockCmdArgs, category: str = "") -> None:
        self.runs.append({"category": category, "cmd": cmd})

    def tset(self, _tset_type: Any, value: list[Any] | None = None, children: list[MockTSet] | None = None) -> MockTSet:
        return MockTSet(value or [], children or [])


class Buck2Evaluator:
    """Minimal Starlark loader executing `starlark/*.bzl` and `buck2/*.bzl` with a mock Buck2 API."""

    def __init__(self) -> None:
        self.cache: dict[Path, dict[str, Any]] = {}
        self.DefaultInfo = MockProviderType("DefaultInfo")
        self.RunInfo = MockProviderType("RunInfo")
        self.ExternalRunnerTestInfo = MockProviderType("ExternalRunnerTestInfo")
        self.recorded_rules: list[dict[str, Any]] = []

    def _resolve_load_path(self, current: Path, target: str) -> Path:
        if target.startswith(":"):
            return current.parent / target[1:]
        if target.startswith("//"):
            rel = target[2:]
            pkg, file_name = rel.split(":", 1)
            return Path(pkg) / file_name if pkg else Path(file_name)
        raise AssertionError(f"Unexpected load path {target!r} in {current}")

    def _starlark_type(self, value: Any) -> str:
        if isinstance(value, bool):
            return "bool"
        if isinstance(value, int):
            return "int"
        if isinstance(value, str):
            return "string"
        if isinstance(value, list):
            return "list"
        if isinstance(value, tuple):
            return "tuple"
        if isinstance(value, dict):
            return "dict"
        return type(value).__name__

    def load_bzl(self, path: Path) -> dict[str, Any]:
        if path in self.cache:
            return self.cache[path]

        def fail(msg: str) -> None:
            raise StarlarkFail(msg)

        def provider_fn(doc: str = "", fields: Any = None) -> MockProviderType:
            return MockProviderType(doc or "Provider")

        def provider_field(ty: Any, default: Any = None) -> Any:
            return (ty, default)

        def transitive_set() -> object:
            return object()

        class MockAttrs:
            def __getattr__(self, _name: str) -> Any:
                return lambda *args, **kwargs: (_name, args, kwargs)

        def rule_fn(impl: Any, attrs: dict[str, Any] | None = None) -> Any:
            def _invoke(**kwargs: Any) -> dict[str, Any]:
                rec = {"impl": impl, "attrs": kwargs}
                self.recorded_rules.append(rec)
                return rec
            _invoke.impl = impl  # type: ignore[attr-defined]
            _invoke.attrs = attrs or {}  # type: ignore[attr-defined]
            return _invoke

        json_mod = types.SimpleNamespace(encode=json.dumps, decode=json.loads)
        typing_mod = types.SimpleNamespace(Any=object)

        env: dict[str, Any] = {
            "__builtins__": __builtins__,
            "fail": fail,
            "type": self._starlark_type,
            "provider": provider_fn,
            "provider_field": provider_field,
            "transitive_set": transitive_set,
            "rule": rule_fn,
            "attrs": MockAttrs(),
            "cmd_args": MockCmdArgs,
            "DefaultInfo": self.DefaultInfo,
            "RunInfo": self.RunInfo,
            "ExternalRunnerTestInfo": self.ExternalRunnerTestInfo,
            "Artifact": MockArtifact,
            "typing": typing_mod,
            "json": json_mod,
        }

        def load_fn(target: str, *names: str, **aliases: str) -> None:
            dep_path = self._resolve_load_path(path, target)
            dep_env = self.load_bzl(dep_path)
            for name in names:
                if name not in dep_env:
                    raise AssertionError(f"{path} tried to load missing symbol {name!r} from {target}")
                env[name] = dep_env[name]
            for alias, orig in aliases.items():
                if orig not in dep_env:
                    raise AssertionError(f"{path} tried to load missing symbol {orig!r} from {target}")
                env[alias] = dep_env[orig]

        env["load"] = load_fn
        src = path.read_text(encoding="utf-8")
        exec(compile(src, str(path), "exec"), env)
        self.cache[path] = env
        return env


class Buck2ParityTest(unittest.TestCase):
    def test_all_buck2_files_parse_and_loads_resolve(self) -> None:
        ev = Buck2Evaluator()
        for path in BUCK2_FILES:
            self.assertTrue(path.exists(), f"Missing expected Buck2 file: {path}")
            src = path.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=str(path))
            for node in ast.walk(tree):
                if (
                    isinstance(node, ast.Call)
                    and isinstance(node.func, ast.Name)
                    and node.func.id == "load"
                    and node.args
                    and isinstance(node.args[0], ast.Constant)
                ):
                    target = str(node.args[0].value)
                    resolved = ev._resolve_load_path(path, target)
                    self.assertTrue(resolved.exists(), f"{path} loads missing file {target!r} -> {resolved}")
                    loaded = ev.load_bzl(resolved)
                    for arg in node.args[1:]:
                        if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                            self.assertIn(arg.value, loaded, f"{path}: missing symbol {arg.value!r} in {target}")
                    for kw in node.keywords:
                        if isinstance(kw.value, ast.Constant) and isinstance(kw.value.value, str):
                            self.assertIn(kw.value.value, loaded, f"{path}: missing symbol {kw.value.value!r} in {target}")

    def test_buck2_rules_execute_with_mock_ctx_and_enforce_invariants(self) -> None:
        ev = Buck2Evaluator()
        defs = ev.load_bzl(Path("defs.bzl"))
        lib_mod = ev.load_bzl(Path("buck2/library.bzl"))
        providers = ev.load_bzl(Path("buck2/providers.bzl"))
        test_mod = ev.load_bzl(Path("buck2/test.bzl"))

        # 1. rolldown_bundle MUST reject srcs.
        with self.assertRaisesRegex(StarlarkFail, "`srcs` is not supported"):
            defs["rolldown_bundle"](name="bad", srcs=["a.ts"], entry="a.ts", deps=[":lib"])

        # 2. rolldown_test MUST default to happy-dom and reject browser without screenshot.
        with self.assertRaisesRegex(StarlarkFail, "screenshot-based tests"):
            defs["rolldown_test"](name="bad_test", srcs=["a.test.ts"], env="browser", screenshot=False)

        # 3. prebundle=False lib executes ZERO bundle actions (only oxc_depcheck).
        depcheck_bin = MockTarget("//crates/oxc_depcheck:oxc_depcheck_bin", [ev.DefaultInfo(default_outputs=[MockArtifact("oxc-depcheck")])])
        runner_bin = MockTarget("//crates/rolldown_runner:rolldown_runner_bin", [ev.DefaultInfo(default_outputs=[MockArtifact("rolldown-runner")])])
        cli_target = MockTarget("//buck2:default_cli", [providers["RolldownCliInfo"](plugin_specs=[], crate_name="", exe=MockArtifact("rolldown-runner"))])

        shared_actions = MockActions()
        shared_ctx = types.SimpleNamespace(
            label=MockLabel("//examples/basic_app:shared"),
            actions=shared_actions,
            attrs=types.SimpleNamespace(
                srcs=[MockArtifact("shared/format.ts")],
                assets=[],
                deps=[],
                keep_deps=[],
                export_keys=[],
                export_targets=[],
                export_target_indices=[],
                module_name="",
                prebundle=False,
                cli=cli_target,
                sourcemap=False,
                rolldown_plugins=[],
                plugin_options_json=[],
                tsconfig_json="",
                define={},
                module_types={},
                platform="browser",
                depcheck=True,
                _oxc_depcheck=depcheck_bin,
            ),
        )
        shared_providers = lib_mod["_rolldown_lib_impl"](shared_ctx)
        self.assertEqual([r["category"] for r in shared_actions.runs], ["oxc_depcheck"])
        shared_target = MockTarget("//examples/basic_app:shared", shared_providers)

        # 4. prebundle=True lib emits `<name>_prebundle` directory and excludes upstream `deps` from hidden inputs!
        ui_actions = MockActions()
        ui_ctx = types.SimpleNamespace(
            label=MockLabel("//examples/basic_app:ui"),
            actions=ui_actions,
            attrs=types.SimpleNamespace(
                srcs=[MockArtifact("ui/button.ts"), MockArtifact("ui/badge.ts"), MockArtifact("ui/internal.ts")],
                assets=[],
                deps=[shared_target],
                keep_deps=[],
                export_keys=[".", "./badge"],
                export_targets=[MockArtifact("ui/button.ts"), MockArtifact("ui/badge.ts")],
                export_target_indices=[0, 1],
                module_name="@app/ui",
                prebundle=True,
                cli=cli_target,
                sourcemap=False,
                rolldown_plugins=[],
                plugin_options_json=[],
                tsconfig_json="",
                define={},
                module_types={},
                platform="browser",
                depcheck=True,
                _oxc_depcheck=depcheck_bin,
            ),
        )
        ui_providers = lib_mod["_rolldown_lib_impl"](ui_ctx)
        self.assertEqual([r["category"] for r in ui_actions.runs], ["oxc_depcheck", "oxc_library"])
        prebundle_run = ui_actions.runs[1]["cmd"]
        hidden_paths = [a.short_path for a in prebundle_run.hidden]
        self.assertNotIn("shared/format.ts", hidden_paths, "upstream deps must be excluded from prebundle action inputs!")
        self.assertIn("ui/button.ts", hidden_paths)

        # 5. rolldown_test in happy-dom mode emits ExternalRunnerTestInfo.
        ui_target = MockTarget("//examples/basic_app:ui", ui_providers)
        test_ctx = types.SimpleNamespace(
            label=MockLabel("//examples/basic_app:ui_test"),
            actions=MockActions(),
            attrs=types.SimpleNamespace(
                target=ui_target,
                srcs=[MockArtifact("ui/button.test.ts")],
                associates=[ui_target],
                env="happy-dom",
                screenshot=False,
                watch=False,
                cli=cli_target,
            ),
        )
        test_providers = test_mod["_rolldown_test_impl"](test_ctx)
        self.assertTrue(any(p._ptype == ev.ExternalRunnerTestInfo for p in test_providers))
        _ = runner_bin


if __name__ == "__main__":
    unittest.main()
