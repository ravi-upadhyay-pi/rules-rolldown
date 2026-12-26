"""Checks the files that the example app builds to."""

import pathlib
import re
import sys
import unittest

BUNDLE = pathlib.Path(sys.argv[1])


class AppOutputTest(unittest.TestCase):
    def test_page_loads_script_and_stylesheet(self):
        page = (BUNDLE / "index.html").read_text()
        for tag in ['src="./app.mjs"', 'href="./app.css"', "<title>rules-rolldown example</title>"]:
            self.assertIn(tag, page)

    def test_stylesheet_points_at_copied_image(self):
        styles = (BUNDLE / "app.css").read_text()
        image = re.search(r'url\("?([^")]+)"?\)', styles).group(1)
        self.assertTrue((BUNDLE / image).is_file(), styles)

    def test_script_contains_only_production_react(self):
        script = (BUNDLE / "app.mjs").read_text()
        self.assertIn("PRESSED", script)
        self.assertNotIn("Download the React DevTools", script)


if __name__ == "__main__":
    unittest.main(argv=sys.argv[:1])
