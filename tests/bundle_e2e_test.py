#!/usr/bin/env python3
# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""End-to-end verification of real Rolldown Bazel outputs for `//examples/basic_app`."""

from __future__ import annotations

import subprocess
import unittest
from pathlib import Path


class BasicAppBundleE2ETest(unittest.TestCase):
    def test_prebundle_ui_emits_multi_export_mjs_and_shared_chunk_with_externals(self) -> None:
        prebundle_dir = Path("examples/basic_app/ui_prebundle")
        self.assertTrue(prebundle_dir.is_dir(), f"Missing prebundle dir {prebundle_dir}")

        button_mjs = (prebundle_dir / "ui/button.mjs").read_text(encoding="utf-8")
        badge_mjs = (prebundle_dir / "ui/badge.mjs").read_text(encoding="utf-8")

        # Declared upstream deps remain external so they are never duplicated in intermediate layers.
        self.assertIn('"react"', button_mjs)
        self.assertIn("shared/format", button_mjs)
        # Scoped oxc_define_plugin transformed __DEV__ in prod mode.
        self.assertNotIn("__DEV__", button_mjs)
        # Shared private helper `ui/internal.ts` is split into a shared `chunk-*.mjs`.
        chunks = list(prebundle_dir.glob("chunk-*.mjs"))
        self.assertGreaterEqual(len(chunks), 1, f"Expected shared chunk in {list(prebundle_dir.rglob('*'))}")
        self.assertIn("chunk-", badge_mjs)

    def test_final_app_bundle_emits_valid_mjs_with_banner_and_index_html(self) -> None:
        bundle_dir = Path("examples/basic_app/app_rolldown_bundle")
        self.assertTrue(bundle_dir.is_dir(), f"Missing bundle dir {bundle_dir}")

        app_mjs = (bundle_dir / "app.mjs").read_text(encoding="utf-8")
        index_html = (bundle_dir / "index.html").read_text(encoding="utf-8")

        self.assertTrue(
            app_mjs.startswith("// Built by rules-rolldown (basic_app)\n"),
            f"Expected custom banner at top of app.mjs:\n{app_mjs[:200]}",
        )
        self.assertIn("rules-rolldown", app_mjs)
        self.assertIn("Hello, ", app_mjs)
        self.assertIn("mountApp", app_mjs)
        self.assertNotIn('from "react"', app_mjs)

        self.assertIn("<title>rules-rolldown Basic App</title>", index_html)
        self.assertIn('<script type="module" src="./app.mjs"></script>', index_html)

    def test_raw_source_dev_server_once_smoke_succeeds(self) -> None:
        dev_bin = Path("examples/basic_app/app_dev.sh")
        self.assertTrue(dev_bin.exists(), f"Missing dev launcher {dev_bin}")
        res = subprocess.run(
            [str(dev_bin), "--once"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(res.returncode, 0, f"stdout={res.stdout}\nstderr={res.stderr}")
        self.assertIn("DEV READY //examples/basic_app:app", res.stdout)
        self.assertIn("index.html", res.stdout)


if __name__ == "__main__":
    unittest.main()
