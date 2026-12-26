"""Checks that `rolldown-npm add` reproduces the checked-in store from the saved registry."""

import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

NPM = pathlib.Path(sys.argv[1]).resolve()
STORE = pathlib.Path("tests/npm_store/npm")
SOURCE = pathlib.Path(__file__).resolve().parent / "npm"
REQUESTS = ["react", "react-dom", "ms", "@demo/clock"]


def generated_files(store):
    files = [path for path in store.rglob("*") if path.is_file()]
    return {
        str(path.relative_to(store)): path.read_text()
        for path in files
        if "registry" not in path.relative_to(store).parts
    }


class StoreTest(unittest.TestCase):
    def test_add_reproduces_store(self):
        with tempfile.TemporaryDirectory() as root:
            root = pathlib.Path(root)
            (root / "MODULE.bazel").touch()
            store = root / STORE
            shutil.copytree(SOURCE / "registry", store / "registry")
            registry = str(STORE / "registry")
            subprocess.run(
                [NPM, "add", *REQUESTS, "--dir", str(STORE), "--registry", registry],
                cwd=root,
                check=True,
            )
            self.maxDiff = None
            self.assertEqual(generated_files(store), generated_files(SOURCE))


if __name__ == "__main__":
    unittest.main(argv=sys.argv[:1])
