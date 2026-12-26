#!/usr/bin/env python3
# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""End-to-end positive and negative tests for the real `oxc-depcheck` binary."""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path


def _bin_path() -> Path:
    raw = os.environ["OXC_DEPCHECK_BIN"]
    return Path(raw).resolve()


class OxcDepCheckE2ETest(unittest.TestCase):
    def _run_depcheck(self, root: Path, manifest: dict) -> subprocess.CompletedProcess[str]:
        mf = root / "manifest.json"
        stamp = root / "out.ok"
        mf.write_text(json.dumps(manifest), encoding="utf-8")
        return subprocess.run(
            [str(_bin_path()), "--manifest", str(mf), "--stamp", str(stamp)],
            cwd=root,
            capture_output=True,
            text=True,
        )

    def test_valid_strict_deps_and_exports_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "app").mkdir()
            (root / "app/main.ts").write_text(
                "import { GreetingButton } from '@app/ui';\n"
                "import { StatusBadge } from '@app/ui/badge';\n"
                "export const x = [GreetingButton, StatusBadge];\n",
                encoding="utf-8",
            )
            res = self._run_depcheck(
                root,
                {
                    "label": "//app:entry",
                    "platform": "browser",
                    "srcs": [{"short_path": "app/main.ts", "exec_path": "app/main.ts"}],
                    "deps": [
                        {
                            "label": "//ui:ui",
                            "owned_files": ["ui/button.ts", "ui/badge.ts", "ui/internal.ts"],
                            "module_name": "@app/ui",
                            "exports": {".": "ui/button.ts", "./badge": "ui/badge.ts"},
                        }
                    ],
                },
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertTrue((root / "out.ok").exists())

    def test_undeclared_import_fails_strict_deps(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "app").mkdir()
            (root / "app/main.ts").write_text(
                "import { nope } from '../secret/file';\nexport const x = nope;\n",
                encoding="utf-8",
            )
            res = self._run_depcheck(
                root,
                {
                    "label": "//app:entry",
                    "platform": "browser",
                    "srcs": [{"short_path": "app/main.ts", "exec_path": "app/main.ts"}],
                    "deps": [],
                },
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("cannot resolve import '../secret/file'", res.stderr)

    def test_exports_boundary_blocks_private_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "app").mkdir()
            (root / "app/main.ts").write_text(
                "import { UI_PREFIX } from '../ui/internal';\nexport const x = UI_PREFIX;\n",
                encoding="utf-8",
            )
            res = self._run_depcheck(
                root,
                {
                    "label": "//app:entry",
                    "platform": "browser",
                    "srcs": [{"short_path": "app/main.ts", "exec_path": "app/main.ts"}],
                    "deps": [
                        {
                            "label": "//ui:ui",
                            "owned_files": ["ui/button.ts", "ui/internal.ts"],
                            "module_name": "@app/ui",
                            "exports": {".": "ui/button.ts"},
                        }
                    ],
                },
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("blocked by `exports` boundary", res.stderr)

    def test_unused_dep_and_keep_deps(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "app").mkdir()
            (root / "app/main.ts").write_text("export const ok = 1;\n", encoding="utf-8")
            base_manifest = {
                "label": "//app:entry",
                "platform": "browser",
                "srcs": [{"short_path": "app/main.ts", "exec_path": "app/main.ts"}],
                "deps": [{"label": "//app:extra", "owned_files": ["app/extra.ts"]}],
            }
            fail_res = self._run_depcheck(root, base_manifest)
            self.assertNotEqual(fail_res.returncode, 0)
            self.assertIn("unused direct dependency '//app:extra'", fail_res.stderr)

            pass_res = self._run_depcheck(root, {**base_manifest, "keep_deps": ["//app:extra"]})
            self.assertEqual(pass_res.returncode, 0, pass_res.stderr)

    def test_node_builtin_platform_guard(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "cli.ts").write_text("import fs from 'node:fs';\nexport const f = fs;\n", encoding="utf-8")
            browser_res = self._run_depcheck(
                root,
                {
                    "label": "//cli:web",
                    "platform": "browser",
                    "srcs": [{"short_path": "cli.ts", "exec_path": "cli.ts"}],
                    "deps": [],
                },
            )
            self.assertNotEqual(browser_res.returncode, 0)
            self.assertIn("node:fs", browser_res.stderr)

            node_res = self._run_depcheck(
                root,
                {
                    "label": "//cli:node",
                    "platform": "node",
                    "srcs": [{"short_path": "cli.ts", "exec_path": "cli.ts"}],
                    "deps": [],
                },
            )
            self.assertEqual(node_res.returncode, 0, node_res.stderr)


if __name__ == "__main__":
    unittest.main()
