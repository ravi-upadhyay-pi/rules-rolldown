# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Pure-Starlark test environment policy enforcing browser-only-for-screenshots."""

DEFAULT_TEST_ENV = "happy-dom"
BROWSER_TEST_ENV = "browser"
VALID_TEST_ENVS = (DEFAULT_TEST_ENV, BROWSER_TEST_ENV)

def resolve_test_env(screenshot, requested_env = None):
    """Enforces that browser tests are ONLY enabled for screenshot-based tests.

    Non-screenshot tests always default to `happy-dom`; requesting `browser` without
    `screenshot = True` fails fast at load/analysis time.
    """
    if requested_env != None and requested_env != "" and requested_env not in VALID_TEST_ENVS:
        fail(
            "Unsupported test environment %r (expected one of %r)." %
            (requested_env, list(VALID_TEST_ENVS)),
        )
    if requested_env == BROWSER_TEST_ENV and not screenshot:
        fail("Browser tests are only enabled for screenshot-based tests.")
    if screenshot:
        return BROWSER_TEST_ENV
    return DEFAULT_TEST_ENV

def validate_test_args(name, test_files = None, screenshot = False, env = None):
    """Validates `rolldown_test` load-time invariants and returns the resolved test env."""
    resolved_env = resolve_test_env(screenshot = screenshot, requested_env = env)
    if test_files != None and type(test_files) != "list":
        fail("rolldown_test(%s): `srcs`/`test_files` must be a list" % name)
    return resolved_env

def test_cli_args(
        target_label,
        env,
        screenshot = False,
        watch = False,
        manifest_path = None,
        artifact_path = None,
        test_file_paths = ()):
    """Builds CLI arguments for `rolldown-runner test`."""
    args = [
        "test",
        "--target",
        target_label,
        "--env",
        env,
    ]
    if screenshot:
        args.append("--screenshot")
    if watch:
        args.append("--watch")
    if manifest_path:
        args.extend(["--manifest", manifest_path])
    if artifact_path:
        args.extend(["--artifact", artifact_path])
    for path in test_file_paths:
        args.extend(["--test-file", path])
    return args

def generated_test_target_names(base_name, has_screenshot_tests = False):
    """Returns canonical generated test target names for a lib or bundle."""
    names = [
        "%s_test" % base_name,
        "%s_test_watch" % base_name,
    ]
    if has_screenshot_tests:
        names.extend([
            "%s_screenshot_test" % base_name,
            "%s_screenshot_test_watch" % base_name,
        ])
    return names
