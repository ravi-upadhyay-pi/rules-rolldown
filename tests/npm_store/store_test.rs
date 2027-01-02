//! Checks the store that `rolldown-npm add` writes from a saved registry.

use serde_json::Value;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

/// Packages that the checked-in store was made from.
const PACKAGES: [&str; 4] = ["react", "react-dom", "ms", "@demo/clock"];

#[test]
fn add_saved_registry_writes_checked_in_index() {
    // Arrange: the index of the checked-in store.
    let expected: Value =
        serde_json::from_str(&fs::read_to_string(input("STORE_INDEX_FILE")).unwrap()).unwrap();

    // Act: add the packages that the checked-in store was made from.
    let files = add(&PACKAGES);

    // Assert: the same versions were chosen, with the same tarballs and dependencies.
    assert_eq!(serde_json::from_str::<Value>(&files["tarballs.json"]).unwrap(), expected);
}

#[test]
fn add_saved_registry_writes_only_expected_build_files() {
    // Arrange: the content of every build file.
    let expected = include_str!("expected_store.txt");

    // Act: add the packages that the checked-in store was made from.
    let mut files = add(&PACKAGES);

    // Assert: besides the index, the store has exactly these files.
    assert!(files.remove("tarballs.json").is_some());
    let files = files.iter().map(|(path, content)| format!("==> {path} <==\n{content}"));
    assert_eq!(files.collect::<Vec<_>>().join("\n"), expected);
}

#[test]
fn add_transitive_package_writes_no_public_target() {
    // Arrange: a package that depends on `ms`.
    let package = "@demo/clock";

    // Act: add only that package.
    let files = add(&[package]);

    // Assert: `ms` is in the store, but nothing outside can use it.
    let public: Vec<_> = files
        .iter()
        .filter(|(path, content)| path.as_str() != "BUILD" && content.contains(r#"visibility: ["PUBLIC"]"#))
        .map(|(path, _)| path.as_str())
        .collect();
    assert!(files.contains_key("ms/2.1.3/BUILD"));
    assert_eq!(public, ["scopes/demo/clock/1.2.0/BUILD"]);
}

/// Adds `packages` to an empty store in a temporary workspace laid out like this repository.
///
/// Returns the content of the store's files by path, without the saved tarballs.
fn add(packages: &[&str]) -> BTreeMap<String, String> {
    let workspace = tempdir().unwrap();
    let fixtures = workspace.path().join("tests/npm_store");
    let store = fixtures.join("npm");
    copy_directory(&input("REGISTRY"), &fixtures);
    copy_directory(&input("TARBALLS"), &store);
    fs::write(workspace.path().join("BUILD"), "repo(name: \"test\")\n").unwrap();
    let status = Command::new(input("ROLLDOWN_NPM"))
        .current_dir(&fixtures)
        .arg("add")
        .args(packages)
        .args(["--dir", "npm", "--registry", "registry"])
        .status();
    assert!(status.unwrap().success());
    fs::remove_dir_all(store.join("registry")).unwrap();
    read_directory(&store, &store)
}

/// Content of every file in `directory`, by path relative to `root`.
fn read_directory(root: &Path, directory: &Path) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(read_directory(root, &path));
            continue;
        }
        let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_string();
        files.insert(name, fs::read_to_string(path).unwrap());
    }
    files
}

/// Absolute path of the build input that an environment variable names.
fn input(variable: &str) -> PathBuf {
    fs::canonicalize(env::var(variable).unwrap()).unwrap()
}

fn copy_directory(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let (path, target) = entry.map(|entry| (entry.path(), to.join(entry.file_name()))).unwrap();
        if path.is_dir() {
            copy_directory(&path, &target);
        } else {
            fs::copy(path, target).unwrap();
        }
    }
}
