//! Static files are copied and served unchanged, next to the linked output.

use rules_rolldown::dev::dev;
use rules_rolldown::link::write;
use rules_rolldown::manifest::{Bundle, Mode};
use rules_rolldown::plugin::Registry;
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::symlink;
use std::thread;
use std::time::Duration;
use test_support::{Form, Project};

const PAGE: &str = "<!doctype html><title>Game</title><script type=module src=app.mjs></script>";
const WASM: [u8; 8] = *b"\0asm\x01\0\0\0";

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

fn manifest(project: &Project) -> Bundle {
    serde_json::from_value(spec(project)).unwrap()
}

/// Starts the dev server and returns its port. It runs until the test process exits.
fn start(project: &Project) -> u16 {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let root = project.root().to_path_buf();
    let spec_file = root.join("dev.json");
    fs::write(&spec_file, spec(project).to_string()).unwrap();
    thread::spawn(move || dev(&root, &spec_file, &Registry::default(), "127.0.0.1", port).unwrap());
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

#[test]
fn write_copies_page_and_nested_files() {
    // Arrange: a linked game.
    let project = game();
    let outputs = project.link(Form::Raw, Mode::Production).unwrap();
    let out = project.root().join("dist");

    // Act: write it.
    write(project.root(), &manifest(&project), &outputs, &out).unwrap();

    // Assert: static files are unchanged and sit next to the script.
    assert_eq!(fs::read_to_string(out.join("index.html")).unwrap(), PAGE);
    assert_eq!(fs::read(out.join("game.wasm")).unwrap(), WASM);
    assert_eq!(fs::read(out.join("img/hero.webp")).unwrap(), [0xff, 0xfe]);
    assert!(out.join("app.mjs").is_file());
}

#[test]
fn write_static_file_over_output_fails() {
    // Arrange: a static file named like the entry.
    let project = game().bundle(json!({"static_files": {"app.mjs": "app/index.html"}}));
    let outputs = project.link(Form::Raw, Mode::Production).unwrap();

    // Act: write it.
    let error = write(project.root(), &manifest(&project), &outputs, &project.root().join("dist"));

    // Assert: the clash is reported.
    assert!(error.unwrap_err().to_string().contains("static file app.mjs replaces an output"));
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
fn dev_adds_reload_script_to_static_page() {
    // Arrange: a running dev server.
    let project = game();
    let port = start(&project);

    // Act: load the page and version, edit the page, and load both again.
    let load = |path| String::from_utf8(get(port, path).1).unwrap();
    let before = [load("/"), load("/__version")];
    project.write(&[("app/index.html", "<title>Edited page</title>")]);
    let after = [load("/"), load("/__version")];

    // Assert: both pages are the static file plus the script, and the version moved on.
    assert!(before[0].starts_with(PAGE) && before[0].contains("location.reload()"));
    assert!(after[0].starts_with("<title>Edited page</title>"), "{}", after[0]);
    assert_ne!(before[1], after[1]);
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

#[test]
fn write_copies_static_directories() {
    // Arrange: one directory for the top of the output and one below it.
    let project = game().bundle(json!({"static_files": {".": "public", "sounds": "audio"}}));
    project.write(&[
        ("public/robots.txt", "all"),
        ("public/img/a.txt", "a"),
        ("audio/b/c.txt", "c"),
    ]);
    let outputs = project.link(Form::Raw, Mode::Production).unwrap();
    let out = project.root().join("dist");

    // Act: write the bundle.
    write(project.root(), &manifest(&project), &outputs, &out).unwrap();

    // Assert: both were copied with their structure.
    let read = |path: &str| fs::read_to_string(out.join(path)).unwrap();
    assert_eq!([read("robots.txt"), read("img/a.txt"), read("sounds/b/c.txt")], ["all", "a", "c"]);
}

#[test]
fn write_rejects_noncanonical_static_output_paths() {
    // Arrange: a project whose static_files map tests each invalid output path form.
    let invalid = [
        "",
        ".",
        "./",
        "./foo.txt",
        "foo/",
        "a//b.txt",
        "a/./b.txt",
        "a/../b.txt",
        "../escape.txt",
        "/abs.txt",
        "a\\b.txt",
    ];
    let project = Project::new().library("//app", &[("app/main.ts", "log('main');")], json!({}));
    project.write(&[("app/file.txt", "data")]);
    let outputs = project.link(Form::Raw, Mode::Production).unwrap();
    let out = project.root().join("dist");

    // Act: attempt to write each noncanonical output path.
    let errors: Vec<_> = invalid
        .into_iter()
        .map(|path| {
            let mut bundle = manifest(&project);
            bundle.static_files = [(path.to_string(), "app/file.txt".into())].into();
            (path, write(project.root(), &bundle, &outputs, &out))
        })
        .collect();

    // Assert: every invalid path is rejected before anything is written.
    for (path, result) in errors {
        let error = result.expect_err(&format!("expected `{path}` to fail")).to_string();
        assert!(error.contains("normalized relative path"), "`{path}`: {error}");
    }
    assert!(!out.join("file.txt").exists());
    assert!(!project.root().join("escape.txt").exists());
}

#[test]
fn dev_default_page_links_split_stylesheets_in_order() {
    // Arrange: two entries that share a stylesheet.
    let project = Project::new()
        .library("//shared", &[("shared/shared.css", ".shared { color: red; }")], json!({"name": "shared", "exports": {"./shared.css": "shared/shared.css"}}))
        .library("//app", &[("app/main.ts", "import 'shared/shared.css';\nimport './app.css';"), ("app/app.css", ".app { color: red; }")], json!({"exports": {".": "app/main.ts"}, "deps": {"shared": "//shared"}}))
        .library("//admin", &[("admin/main.ts", "import 'shared/shared.css';")], json!({"exports": {".": "admin/main.ts"}, "deps": {"shared": "//shared"}}))
        .bundle(json!({"entries": {"app": {"library": "//app", "path": null}, "admin": {"library": "//admin", "path": null}}}));
    let port = start(&project);

    // Act: open the page, and each stylesheet that it links.
    let page = String::from_utf8(get(port, "/").1).unwrap();
    let links = page.split("rel=\"stylesheet\" href=\"").skip(1);
    let paths: Vec<_> = links.map(|link| link.split('"').next().unwrap()).collect();
    let styles: String =
        paths.iter().map(|path| String::from_utf8(get(port, path).1).unwrap()).collect();

    // Assert: every rule is there once, and the shared one comes first.
    assert_eq!(paths.len(), 2, "{page}");
    assert_eq!(styles.matches(".shared").count(), 1, "{styles}");
    assert!(styles.find(".shared") < styles.find(".app"), "{styles}");
}

#[test]
fn dev_answers_directory_with_its_page() {
    // Arrange: a page in a directory.
    let project = game().bundle(json!({"static_files": {"admin/index.html": "admin.html"}}));
    project.write(&[("admin.html", "<title>Admin</title>")]);
    let port = start(&project);

    // Act: ask for the directory in both ways.
    let pages = ["/admin", "/admin/"].map(|path| String::from_utf8(get(port, path).1).unwrap());

    // Assert: both are the page, which reloads like the first one.
    for page in pages {
        assert!(page.starts_with("<title>Admin</title>") && page.contains("/__version"), "{page}");
    }
}
