//! Static files are copied and served unchanged, next to the linked output.

use rules_rolldown::link::write;
use rules_rolldown::manifest::{Bundle, Mode};
use serde_json::{Value, json};
use std::fs;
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
