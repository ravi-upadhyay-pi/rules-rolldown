//! Static files are copied and served unchanged, next to the linked output.

mod common;

use common::{Form, Project};
use rules_rolldown::dev::dev;
use rules_rolldown::link::write;
use rules_rolldown::manifest::{Bundle, Mode};
use rules_rolldown::plugin::Registry;
use serde_json::json;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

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

fn manifest(project: &Project) -> Bundle {
    let mut bundle = project.bundle.clone();
    bundle["libraries"] = json!(project.libraries);
    serde_json::from_value(bundle).unwrap()
}

/// Starts the dev server and returns its port. It runs until the test process exits.
fn start(project: &Project) -> u16 {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let root = project.root().to_path_buf();
    let bundle = manifest(project);
    thread::spawn(move || dev(&root, &bundle, &Registry::default(), "127.0.0.1", port).unwrap());
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        thread::sleep(Duration::from_millis(10));
    }
    port
}

/// The response headers and body for `path`.
fn get(port: u16, path: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\n\r\n").unwrap();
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
