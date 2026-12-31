//! The dev server links again after edits, and tells the page.

use rules_rolldown::dev::{Address, dev};
use rules_rolldown::plugin::rolldown::{HookAddonArgs, HookInjectionOutputReturn, HookUsage};
use rules_rolldown::plugin::{BundleContext, BundlePlugin, Registry};
use serde::Deserialize;
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use test_support::Project;

const PAGE: &str = "<!doctype html><title>Game</title><body><script type=module src=app.mjs></script></BODY></html>";
const WASM: [u8; 8] = *b"\0asm\x01\0\0\0";
const TIMEOUT: Duration = Duration::from_secs(30);

/// A game with its own page, a binary, and a nested image that is not valid UTF-8.
fn game() -> Project {
    let project = Project::new()
        .library("//app", &[("app/main.ts", "log('main');")], json!({}))
        .bundle(json!({"static_files": {
            "index.html": "app/index.html",
            "game.wasm": "app/game.wasm",
            "img/hero.webp": "app/hero.webp",
        }}));
    project.write(&[("app/index.html", PAGE)]);
    fs::write(project.root().join("app/game.wasm"), WASM).unwrap();
    fs::write(project.root().join("app/hero.webp"), [0xff, 0xfe]).unwrap();
    project
}

fn spec(project: &Project) -> Value {
    let mut bundle = project.bundle.clone();
    bundle["libraries"] = json!(project.libraries);
    bundle
}

/// Starts the dev server and returns its port. It runs until the test process exits.
fn start(project: &Project) -> u16 {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = Address { base: "/".into(), host: "127.0.0.1".into(), port };
    let root = project.root().to_path_buf();
    let spec_file = root.join("dev.json");
    fs::write(&spec_file, spec(project).to_string()).unwrap();
    thread::spawn(move || dev(&root, &spec_file, &registry(), &address).unwrap());
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        thread::sleep(Duration::from_millis(10));
    }
    port
}

/// The response headers and body for `path`.
fn get(port: u16, path: &str) -> (String, Vec<u8>) {
    request(port, &format!("GET {path} HTTP/1.1"))
}

fn request(port: u16, request: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(stream, "{request}\r\n\r\n").unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let end = response.windows(4).position(|window| window == b"\r\n\r\n").unwrap();
    (String::from_utf8(response[..end].to_vec()).unwrap(), response[end + 4..].to_vec())
}

/// Starts the code with the text of a file.
#[derive(Debug, Deserialize)]
struct Note {
    file: PathBuf,
}

impl BundlePlugin for Note {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Banner
    }

    async fn banner(&self, _: &BundleContext, _: &HookAddonArgs) -> HookInjectionOutputReturn {
        Ok(Some(format!("// {}", fs::read_to_string(&self.file)?)))
    }
}

fn registry() -> Registry {
    let mut registry = Registry::default();
    registry.bundle::<Note, _>("note", |note, _, _| note).unwrap();
    registry
}

/// The JSON of server-sent events, as an open page gets them.
struct Events(BufReader<TcpStream>);

impl Events {
    fn open(port: u16) -> Events {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        write!(stream, "GET /__events HTTP/1.1\r\n\r\n").unwrap();
        Events(BufReader::new(stream))
    }

    fn next(&mut self) -> Value {
        let mut lines = self.0.by_ref().lines().map(Result::unwrap);
        let data = lines.find_map(|line| line.strip_prefix("data: ").map(str::to_string));
        serde_json::from_str(&data.unwrap()).unwrap()
    }
}

#[test]
fn dev_page_has_client_before_end_of_body() {
    // Arrange: a page of the project's own.
    let project = game();
    let port = start(&project);

    // Act: open it.
    let page = String::from_utf8(get(port, "/").1).unwrap();

    // Assert: only the client was added, and the page still ends as before.
    let (before, rest) = page.split_once("<script>").unwrap();
    assert!(PAGE.starts_with(before) && before.ends_with("</script>"), "{page}");
    assert!(rest.contains("/__events") && rest.ends_with("</script>\n</BODY></html>"), "{page}");
}

#[test]
fn dev_tells_page_about_edit_error_and_recovery() {
    // Arrange: an open page.
    let project = game();
    let port = start(&project);
    let mut events = Events::open(port);
    let first = events.next();
    let edit = |code| project.write(&[("app/main.ts", code)]);

    // Act: edit the code, break it, and repair it.
    edit("log('edited');");
    let edited = events.next();
    edit("log('broken'");
    let broken = events.next();
    let served = String::from_utf8(get(port, "/app.mjs").1).unwrap();
    edit("log('repaired');");
    let repaired = events.next();
    let latest = String::from_utf8(get(port, "/app.mjs").1).unwrap();

    // Assert: good code has a new version, and an error keeps what worked.
    assert_ne!(first["version"], edited["version"]);
    assert_eq!(edited["version"], broken["version"]);
    assert_ne!(broken["version"], repaired["version"]);
    assert!(broken["error"].as_str().unwrap().contains("app/main.ts"), "{broken}");
    assert_eq!([&first["error"], &edited["error"], &repaired["error"]], [&Value::Null; 3]);
    assert!(served.contains("edited") && latest.contains("repaired"), "{served}{latest}");
}

#[test]
fn dev_starts_with_broken_code() {
    // Arrange: code that never worked.
    let project = game();
    project.write(&[("app/main.ts", "log('broken'")]);
    let port = start(&project);
    let navigate = || request(port, "GET / HTTP/1.1\r\nAccept: text/html");

    // Act: open the page, and again after repairing the code.
    let broken = String::from_utf8(navigate().1).unwrap();
    let error = Events::open(port).next();
    project.write(&[("app/main.ts", "log('repaired');")]);
    let repaired = String::from_utf8(navigate().1).unwrap();

    // Assert: a page is there to show the error, and then the real one.
    assert!(broken.contains("/__events") && !broken.contains("Game"), "{broken}");
    assert!(error["error"].is_string(), "{error}");
    assert!(repaired.contains("Game"), "{repaired}");
}

#[test]
fn dev_links_again_after_edit_of_plugin_input() {
    // Arrange: a plugin that adds the text of a file to the code.
    let mut project = game();
    project.write(&[("note.txt", "first")]);
    project.bundle["plugins"] = json!([{
        "name": "note",
        "modes": ["development", "production"],
        "options": {"file": project.root().join("note.txt")},
        "inputs": ["note.txt"],
    }]);
    let port = start(&project);
    let load = || String::from_utf8(get(port, "/app.mjs").1).unwrap();

    // Act: load the code, edit the file, and load the code again.
    let before = load();
    project.write(&[("note.txt", "second")]);
    let after = load();

    // Assert: each has the text of its time.
    assert!(before.contains("// first") && after.contains("// second"), "{before}{after}");
}

#[test]
fn dev_page_reloads_and_shows_errors_in_browser() {
    // Arrange: code that reports itself and the error over its page, open in a browser.
    let reports = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reports.local_addr().unwrap();
    let code = |text: &str| {
        format!(
            "const report = (text: string) => {{ new Image().src = `http://{address}/${{encodeURIComponent(text)}}`; }};
            new MutationObserver(() => {{
              const error = document.getElementById('rolldown-error');
              if (error) report(error.textContent!.includes('app/main.ts') ? 'error' : 'other');
            }}).observe(document.documentElement, {{ childList: true }});
            report('{text}');"
        )
    };
    let next = || {
        let (stream, _) = reports.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line.split(' ').nth(1).unwrap().trim_start_matches('/').to_string()
    };
    let project = game();
    project.write(&[("app/main.ts", &code("first"))]);
    let port = start(&project);
    let program = env::var("ROLLDOWN_BROWSER").unwrap_or_else(|_| "google-chrome".into());
    let profile = project.root().join("profile");
    let mut browser = Command::new(program)
        .env("HOME", &profile)
        .args(["--headless=new", "--no-sandbox", "--no-first-run"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("http://127.0.0.1:{port}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    // Act: edit the code, break it, and repair it, each after the browser showed the last one.
    let first = next();
    project.write(&[("app/main.ts", &code("second"))]);
    let second = next();
    project.write(&[("app/main.ts", "broken(")]);
    let error = next();
    project.write(&[("app/main.ts", &code("third"))]);
    let third = next();
    browser.kill().unwrap();
    browser.wait().unwrap();

    // Assert: the page followed without anyone reloading it.
    assert_eq!([first, second, error, third], ["first", "second", "error", "third"]);
}

#[test]
fn dev_serves_binary_files_with_plain_types() {
    // Arrange: a running dev server.
    let project = game();
    let port = start(&project);

    // Act: request a binary, a nested image, and a script.
    let (wasm, wasm_body) = get(port, "/game.wasm");
    let (image, image_body) = get(port, "/img/hero.webp");
    let (script, _) = get(port, "/app.mjs");

    // Assert: bodies are intact, and only text names a charset.
    assert!(wasm.contains("Content-Type: application/wasm\r\n"), "{wasm}");
    assert!(image.contains("Content-Type: image/webp\r\n"), "{image}");
    assert!(script.contains("Content-Type: text/javascript; charset=utf-8\r\n"), "{script}");
    assert_eq!((wasm_body, image_body), (WASM.to_vec(), vec![0xff, 0xfe]));
}

#[test]
fn dev_answers_while_another_connection_is_idle() {
    // Arrange: a connection that never sends a request, as browsers open in advance.
    let project = game();
    let port = start(&project);
    let _idle = TcpStream::connect(("127.0.0.1", port)).unwrap();

    // Act: request the page.
    let (headers, _) = get(port, "/");

    // Assert: it is answered.
    assert!(headers.starts_with("HTTP/1.1 200 OK"), "{headers}");
}

#[test]
fn dev_answers_range_requests() {
    // Arrange: a recording to seek in, with a space in its name.
    let project = game().bundle(json!({"static_files": {"my song.mp3": "app/song.mp3"}}));
    project.write(&[("app/song.mp3", "0123456789")]);
    let port = start(&project);
    let get_range =
        |range: &str| request(port, &format!("GET /my%20song.mp3 HTTP/1.1\r\nRange: {range}"));

    // Act: ask for a middle part, the rest, the last bytes, and a part past the end.
    let responses = ["bytes=2-4", "bytes=7-", "bytes=-2", "bytes=10-"].map(get_range);

    // Assert: each part comes with its position in the file.
    let [middle, rest, last, past] = &responses;
    assert!(middle.0.starts_with("HTTP/1.1 206 ") && middle.0.contains("bytes 2-4/10"));
    assert!(past.0.starts_with("HTTP/1.1 416 ") && past.0.contains("bytes */10"), "{}", past.0);
    let bodies = [middle, rest, last, past].map(|(_, body)| String::from_utf8_lossy(body));
    assert_eq!(bodies, ["234", "789", "89", ""]);
}

#[test]
fn dev_answers_head_without_body() {
    // Arrange: a running dev server.
    let project = game();
    let port = start(&project);

    // Act: ask only for the headers of a file.
    let (headers, body) = request(port, "HEAD /game.wasm HTTP/1.1");

    // Assert: the size is there and the content is not.
    assert!(headers.contains("Content-Length: 8\r\n"), "{headers}");
    assert!(body.is_empty());
}

#[test]
fn dev_follows_generated_file_that_moves() {
    // Arrange: a running dev server whose spec is a symlink, as in Buck2's output directory.
    let mut project = game();
    let port = start(&project);
    let before = get(port, "/game.wasm").1;
    project.write(&[("rebuilt/game.wasm", "new")]);
    project.bundle["static_files"]["game.wasm"] = json!("rebuilt/game.wasm");
    project.write(&[("rebuilt/dev.json", &spec(&project).to_string())]);

    // Act: point the spec at a build that wrote the binary somewhere else.
    fs::remove_file(project.root().join("dev.json")).unwrap();
    symlink(project.root().join("rebuilt/dev.json"), project.root().join("dev.json")).unwrap();
    let after = get(port, "/game.wasm").1;

    // Assert: the new binary is served.
    assert_eq!((before, after), (WASM.to_vec(), b"new".to_vec()));
}
