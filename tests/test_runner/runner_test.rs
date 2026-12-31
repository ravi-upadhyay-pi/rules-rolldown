//! Runs tests that fail, in every environment, and checks what is reported.

use std::env;
use std::path::Path;
use std::process::{Command, Output};

/// Runs `entries` of the failing bundle in `environment`.
fn run(environment: &str, entries: &[&str], arguments: &[&str]) -> Output {
    let path = |name: &str| env::var(name).unwrap();
    let bundle = if environment == "node" { "NODE_BUNDLE" } else { "BROWSER_BUNDLE" };
    Command::new(path("RUNNER"))
        .args(["test", "--env", environment, "--bundle", &path(bundle), "--node", &path("NODE")])
        .args(["--dom", &path("DOM")])
        .args(arguments)
        .args(entries)
        .output()
        .unwrap()
}

/// Everything that a run printed.
fn text(output: &Output) -> String {
    [&output.stdout, &output.stderr]
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .concat()
}

const ENVIRONMENTS: [&str; 3] = ["node", "happy-dom", "browser"];

#[test]
fn test_stack_names_original_lines() {
    // Arrange: where the error is made, and where that is called.
    let positions = ["failing_code.ts:3:", "throws.test.ts:9:"];

    // Act: run the test that throws.
    let outputs = ENVIRONMENTS.map(|environment| run(environment, &["throws.test"], &[]));

    // Assert: it fails, and the stack has both.
    for output in outputs {
        let text = text(&output);
        assert!(!output.status.success(), "{text}");
        assert!(text.contains("expected failure"), "{text}");
        for position in positions {
            assert!(text.contains(position), "{position}: {text}");
        }
    }
}

#[test]
fn test_shows_what_code_logs() {
    // Arrange: text that the failing test logs first.
    let message = "before";

    // Act: run it.
    let outputs = ENVIRONMENTS.map(|environment| run(environment, &["throws.test"], &[]));

    // Assert: it is there, with the object, also from the browser.
    for output in outputs {
        let text = text(&output);
        assert!(text.contains(message) && text.contains("42"), "{text}");
    }
}

#[test]
fn test_unhandled_rejection_fails() {
    // Arrange: the reason of a rejection that nothing waits for.
    let reason = "nobody handles this";

    // Act: run the test that leaves it.
    let outputs = ENVIRONMENTS.map(|environment| run(environment, &["rejects.test"], &[]));

    // Assert: it fails with the reason.
    for output in outputs {
        let text = text(&output);
        assert!(!output.status.success() && text.contains(reason), "{text}");
    }
}

#[test]
fn test_failure_does_not_stop_others() {
    // Arrange: a failing test, one that handles its rejection, and another failing one.
    let entries = ["throws.test", "passes.test", "rejects.test"];

    // Act: run them together.
    let outputs = ENVIRONMENTS.map(|environment| run(environment, &entries, &[]));

    // Assert: both failures are reported, and the other test is not.
    for output in outputs {
        let text = text(&output);
        assert!(
            text.contains("throws.test failed") && text.contains("rejects.test failed"),
            "{text}"
        );
        assert!(!text.contains("passes.test failed"), "{text}");
    }
}

#[test]
fn test_screenshot_starts_browser_once() {
    // Arrange: a browser that notes each start before it runs.
    let directory = env::temp_dir().join(format!("starts-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let (starts, script) = (directory.join("starts"), directory.join("browser"));
    let browser = env::var("ROLLDOWN_BROWSER").unwrap_or_else(|_| "google-chrome".into());
    let code = format!("#!/bin/sh\necho start >> {}\nexec {browser} \"$@\"\n", starts.display());
    std::fs::write(&script, code).unwrap();
    make_executable(&script);

    // Act: run a test with a screenshot.
    let arguments = ["--screenshot", "--browser", script.to_str().unwrap()];
    let output = run("browser", &["passes.test"], &arguments);

    // Assert: there is a picture from the only start.
    let text = text(&output);
    assert!(output.status.success(), "{text}");
    let image = text.lines().find_map(|line| line.strip_prefix("screenshot: ")).unwrap();
    assert!(std::fs::read(image).unwrap().starts_with(b"\x89PNG"));
    assert_eq!(std::fs::read_to_string(starts).unwrap(), "start\n");
    std::fs::remove_dir_all(directory).unwrap();
}

fn make_executable(file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let path = env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_bundle(environment: &str, bundle: &Path, entries: &[&str]) -> Output {
    let path = |name: &str| env::var(name).unwrap();
    Command::new(path("RUNNER"))
        .args(["test", "--env", environment, "--bundle"])
        .arg(bundle)
        .args(["--node", &path("NODE"), "--dom", &path("DOM")])
        .args(entries)
        .output()
        .unwrap()
}

#[test]
fn test_browser_throw_ok_fails() {
    // Arrange: a browser bundle that throws the string "ok".
    let bundle = TempDir::new("browser-throw-ok");
    std::fs::write(bundle.0.join("a.test.mjs"), "throw 'ok';").unwrap();

    // Act: run it in the browser.
    let output = run_bundle("browser", &bundle.0, &["a.test"]);

    // Assert: it fails with the thrown value instead of false-passing.
    let text = text(&output);
    assert!(!output.status.success() && text.contains("ok"), "{text}");
}

#[test]
fn test_browser_reject_ok_fails() {
    // Arrange: a browser bundle with an unhandled rejection of "ok".
    let bundle = TempDir::new("browser-reject-ok");
    std::fs::write(bundle.0.join("a.test.mjs"), "Promise.reject('ok');").unwrap();

    // Act: run it in the browser.
    let output = run_bundle("browser", &bundle.0, &["a.test"]);

    // Assert: it fails with the rejection reason instead of false-passing.
    let text = text(&output);
    assert!(!output.status.success() && text.contains("ok"), "{text}");
}

#[test]
fn test_node_path_with_hash_passes() {
    // Arrange: a Node bundle inside a directory whose name contains '#'.
    let bundle = TempDir::new("node#hash");
    std::fs::write(bundle.0.join("a.test.mjs"), "export const ok = true;").unwrap();

    // Act: run it in Node.
    let output = run_bundle("node", &bundle.0, &["a.test"]);

    // Assert: it loads the file via pathToFileURL and passes.
    let text = text(&output);
    assert!(output.status.success(), "{text}");
}

#[test]
fn test_node_unsettled_top_level_await_fails() {
    // Arrange: a Node bundle with an unsettled top-level await and no handles.
    let bundle = TempDir::new("node-unsettled-tla");
    std::fs::write(bundle.0.join("a.test.mjs"), "await new Promise(() => {});").unwrap();

    // Act: run it in Node.
    let output = run_bundle("node", &bundle.0, &["a.test"]);

    // Assert: Node exits promptly with a failure instead of hanging.
    let text = text(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("unsettled top-level await"), "{text}");
}

#[test]
fn test_node_awaited_async_and_message_channel_passes() {
    // Arrange: a Node bundle that awaits both a timer and a MessageChannel message.
    let bundle = TempDir::new("node-awaited-async");
    std::fs::write(
        bundle.0.join("a.test.mjs"),
        r#"
await new Promise((resolve) => setTimeout(resolve, 20));
const channel = new MessageChannel();
await new Promise((resolve) => {
  channel.port1.onmessage = resolve;
  channel.port2.postMessage("done");
});
"#,
    )
    .unwrap();

    // Act: run it in Node.
    let output = run_bundle("node", &bundle.0, &["a.test"]);

    // Assert: it completes the awaited work and exits cleanly without hanging.
    let text = text(&output);
    assert!(output.status.success(), "{text}");
}

#[test]
fn test_happy_dom_fetch_meta_url_asset_passes() {
    // Arrange: a happy-dom bundle with an asset fetched via import.meta.url and read via fs.
    let bundle = TempDir::new("happy-dom#asset");
    let outside = bundle.0.parent().unwrap().join(format!("outside-{}.txt", std::process::id()));
    std::fs::write(&outside, "secret").unwrap();
    std::fs::write(bundle.0.join("greeting.txt"), "hello").unwrap();
    std::fs::write(
        bundle.0.join("a.test.mjs"),
        format!(
            r#"
import assert from "node:assert/strict";
import {{ readFile }} from "node:fs/promises";
const url = new URL("./greeting.txt", import.meta.url);
assert.equal((await (await fetch(url)).text()).trim(), "hello");
assert.equal((await (await fetch(url.href)).text()).trim(), "hello");
assert.equal((await (await fetch(new Request(url))).text()).trim(), "hello");
assert.equal((await readFile(url, "utf8")).trim(), "hello");
await assert.rejects(() => fetch(new URL("../{}", import.meta.url)));
"#,
            outside.file_name().unwrap().to_str().unwrap()
        ),
    )
    .unwrap();

    // Act: run it in happy-dom.
    let output = run_bundle("happy-dom", &bundle.0, &["a.test"]);
    let _ = std::fs::remove_file(&outside);

    // Assert: bundle URLs fetch from the virtual server, fs still reads them, and traversal fails.
    let text = text(&output);
    assert!(output.status.success(), "{text}");
}

#[test]
fn test_happy_dom_host_error_stack_maps_original_line() {
    // Arrange: a happy-dom bundle whose host AssertionError originates from a mapped line.
    let bundle = TempDir::new("happy-dom-host-stack");
    std::fs::write(
        bundle.0.join("a.test.mjs"),
        "import assert from 'node:assert/strict';\nassert.equal(1, 2);\n//# sourceMappingURL=a.test.mjs.map\n",
    )
    .unwrap();
    std::fs::write(
        bundle.0.join("a.test.mjs.map"),
        r#"{"version":3,"sources":["orig.ts"],"names":[],"mappings":";AAAA"}"#,
    )
    .unwrap();

    // Act: run it in happy-dom.
    let output = run_bundle("happy-dom", &bundle.0, &["a.test"]);

    // Assert: it fails and maps the host error stack frame to orig.ts:1:.
    let text = text(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("orig.ts:1:"), "{text}");
}
