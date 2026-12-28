//! Lockfiles become package lists, and tarballs unpack only when their hash matches.

#[path = "../../runner/tests/common/mod.rs"]
mod common;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use common::{Form, Project, execute};
use flate2::{Compression, write::GzEncoder};
use rolldown_npm::digest;
use rolldown_npm::lockfile;
use rolldown_npm::packages::{Names, Package, Packages};
use rules_rolldown::manifest::Mode;
use rules_rolldown::tarball::unpack;
use serde_json::json;
use sha2::{Digest, Sha512};
use std::fs;
use std::path::Path;
use tar::{Builder, Header};
use tempfile::tempdir;

/// Writes an npm-style tarball and returns its integrity hash.
fn write_tarball(path: &Path, files: &[(&str, &str)]) -> String {
    let mut builder = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (name, code) in files {
        let mut header = Header::new_gnu();
        header.set_size(code.len() as u64);
        header.set_mode(0o644);
        builder.append_data(&mut header, format!("package/{name}"), code.as_bytes()).unwrap();
    }
    let bytes = builder.into_inner().unwrap().finish().unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, &bytes).unwrap();
    format!("sha512-{}", BASE64_STANDARD.encode(Sha512::digest(&bytes)))
}

/// Tarballs for `app-kit`, which needs helper 1, plus helper 2 and a `react` peer.
fn write_vendor(directory: &Path) -> [String; 4] {
    let tarball = |name: &str, files: &[(&str, &str)]| {
        write_tarball(&directory.join("vendor").join(name), files)
    };
    [
        tarball(
            "app-kit.tgz",
            &[
                ("package.json", r#"{"name": "app-kit", "version": "1.0.0"}"#),
                (
                    "index.js",
                    "module.exports = 'kit ' + require('helper') + ' ' + require('react');",
                ),
            ],
        ),
        tarball(
            "helper-1.tgz",
            &[
                ("package.json", r#"{"name": "helper", "version": "1.0.0"}"#),
                ("index.js", "module.exports = 'one';"),
            ],
        ),
        tarball(
            "helper-2.tgz",
            &[
                ("package.json", r#"{"name": "helper", "version": "2.0.0"}"#),
                ("index.js", "module.exports = 'two';"),
            ],
        ),
        tarball(
            "react.tgz",
            &[
                ("package.json", r#"{"name": "react", "version": "19.0.0"}"#),
                ("index.js", "module.exports = 'react';"),
            ],
        ),
    ]
}

/// Unpacks every locked package, links an app against them, and returns what it logged.
fn install_and_run(directory: &Path, lock: &Packages) -> Vec<String> {
    let mut project = Project::new();
    for (key, package) in &lock.packages {
        let tarball = directory.join(package.url.strip_prefix("file:").unwrap());
        unpack(&tarball, &package.integrity, &project.root().join("npm").join(key)).unwrap();
        project.packages.push(json!({
            "id": key, "name": package.name, "directory": format!("npm/{key}"), "deps": package.deps,
        }));
    }
    let project = project.library(
        "//app",
        &[(
            "app/main.ts",
            "import kit from 'app-kit';\nimport helper from 'helper';\nlog(`${kit}, ${helper}`);",
        )],
        json!({"deps": lock.direct}),
    );
    execute(&project.link(Form::Raw, Mode::Production).unwrap(), "app")
}

#[test]
fn read_pnpm_lock_installs_and_runs_offline() {
    // Arrange: a pnpm lockfile over local tarballs with a peer, two versions, and a native extra.
    let directory = tempdir().unwrap();
    let [kit, helper1, helper2, react] = write_vendor(directory.path());
    let text = format!(
        r#"lockfileVersion: '9.0'

settings:
  autoInstallPeers: true

importers:

  .:
    dependencies:
      app-kit:
        specifier: ^1.0.0
        version: 1.0.0(react@19.0.0)
      helper:
        specifier: ^2.0.0
        version: 2.0.0
      sibling:
        specifier: workspace:*
        version: link:packages/sibling
    devDependencies:
      react:
        specifier: ^19.0.0
        version: 19.0.0

packages:

  app-kit@1.0.0:
    resolution: {{integrity: {kit}, tarball: file:vendor/app-kit.tgz}}
    peerDependencies:
      react: '>=19'

  helper@1.0.0:
    resolution: {{integrity: {helper1}, tarball: file:vendor/helper-1.tgz}}

  helper@2.0.0:
    resolution: {{integrity: {helper2}, tarball: file:vendor/helper-2.tgz}}

  native@1.0.0:
    resolution: {{integrity: sha512-unused, tarball: file:vendor/react.tgz}}
    cpu: [x64]
    os: [linux]

  react@19.0.0:
    resolution: {{integrity: {react}, tarball: file:vendor/react.tgz}}

snapshots:

  app-kit@1.0.0(react@19.0.0):
    dependencies:
      helper: 1.0.0
      react: 19.0.0
    optionalDependencies:
      native: 1.0.0

  helper@1.0.0: {{}}

  helper@2.0.0: {{}}

  react@19.0.0: {{}}
"#
    );
    let path = directory.path().join("pnpm-lock.yaml");
    fs::write(&path, text).unwrap();

    // Act: read the lockfile, then install and run an app from it.
    let lock = lockfile::read(&path).unwrap();
    let logs = install_and_run(directory.path(), &lock);

    // Assert: each importer got its own helper, and the native package was left out.
    assert_eq!(logs, ["kit one react, two"]);
    assert_eq!(lock.direct.keys().collect::<Vec<_>>(), ["app-kit", "helper", "react"]);
    let kit = &lock.packages[&lock.direct["app-kit"]];
    assert_eq!(json!(kit.deps), json!({"helper": "helper@1.0.0", "react": "react@19.0.0"}));
}

#[test]
fn read_package_lock_installs_and_runs_offline() {
    // Arrange: an npm lockfile over the same tarballs, with a nested second version.
    let directory = tempdir().unwrap();
    let [kit, helper1, helper2, react] = write_vendor(directory.path());
    let text = json!({
        "name": "root", "lockfileVersion": 3, "requires": true,
        "packages": {
            "": {"dependencies": {"app-kit": "^1.0.0", "helper": "^2.0.0"}, "devDependencies": {"react": "^19.0.0"}},
            "node_modules/app-kit": {"version": "1.0.0", "resolved": "file:vendor/app-kit.tgz", "integrity": kit, "dependencies": {"helper": "^1.0.0"}, "optionalDependencies": {"native": "1.0.0"}, "peerDependencies": {"react": ">=19", "missing": "*"}},
            "node_modules/app-kit/node_modules/helper": {"version": "1.0.0", "resolved": "file:vendor/helper-1.tgz", "integrity": helper1},
            "node_modules/helper": {"version": "2.0.0", "resolved": "file:vendor/helper-2.tgz", "integrity": helper2},
            "node_modules/native": {"version": "1.0.0", "optional": true, "os": ["linux"], "cpu": ["x64"]},
            "node_modules/react": {"version": "19.0.0", "resolved": "file:vendor/react.tgz", "integrity": react},
        },
    });
    let path = directory.path().join("package-lock.json");
    fs::write(&path, text.to_string()).unwrap();

    // Act: read the lockfile, then install and run an app from it.
    let lock = lockfile::read(&path).unwrap();
    let logs = install_and_run(directory.path(), &lock);

    // Assert: the result matches the pnpm install.
    assert_eq!(logs, ["kit one react, two"]);
    assert_eq!(
        json!(lock.packages["app-kit@1.0.0"].deps),
        json!({"helper": "helper@1.0.0", "react": "react@19.0.0"})
    );
}

#[test]
fn read_registry_package_builds_download_url() {
    // Arrange: a scoped, aliased registry package.
    let directory = tempdir().unwrap();
    let path = directory.path().join("pnpm-lock.yaml");
    let text = "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      kit:\n        specifier: npm:@scope/kit@1.2.3\n        version: '@scope/kit@1.2.3'\npackages:\n  '@scope/kit@1.2.3':\n    resolution: {integrity: sha512-abc}\nsnapshots:\n  '@scope/kit@1.2.3': {}\n";
    fs::write(&path, text).unwrap();

    // Act: read it.
    let lock = lockfile::read(&path).unwrap();

    // Assert: the alias maps to the real package and its registry URL.
    assert_eq!(lock.direct["kit"], "@scope/kit@1.2.3");
    assert_eq!(
        lock.packages["@scope/kit@1.2.3"].url,
        "https://registry.npmjs.org/@scope/kit/-/kit-1.2.3.tgz"
    );
}

#[test]
fn unpack_changed_tarball_fails() {
    // Arrange: a tarball replaced after its hash was recorded.
    let directory = tempdir().unwrap();
    let tarball = directory.path().join("pkg.tgz");
    let integrity = write_tarball(&tarball, &[("package.json", "{}")]);
    write_tarball(&tarball, &[("package.json", "{\"changed\": true}")]);

    // Act: unpack it with the old hash.
    let error = unpack(&tarball, &integrity, &directory.path().join("out")).unwrap_err();

    // Assert: nothing is written.
    assert!(format!("{error:#}").contains("integrity mismatch"), "{error:#}");
    assert!(!directory.path().join("out").exists());
}

fn http_package(name: &str, integrity: &str, sha256: Option<String>, size_bytes: Option<u64>) -> Package {
    Package {
        name: name.into(),
        version: "1.0.0".into(),
        integrity: integrity.into(),
        sha256,
        size_bytes,
        url: format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),
        deps: Names::new(),
        peers: Names::new(),
    }
}

#[test]
fn reuse_matching_http_digest_carries_over() {
    // Arrange: an existing lockfile with a matching digest, a changed integrity, and a malformed hash.
    let valid_sha256 = "0123456789abcdef".repeat(4);
    let mut existing = Packages::default();
    existing.packages.insert(
        "same@1.0.0".into(),
        http_package("same", "sha512-same", Some(valid_sha256.clone()), Some(42)),
    );
    existing.packages.insert(
        "changed@1.0.0".into(),
        http_package("changed", "sha512-old", Some(valid_sha256.clone()), Some(99)),
    );
    existing.packages.insert(
        "malformed@1.0.0".into(),
        http_package("malformed", "sha512-ok", Some("not-a-sha256".into()), Some(10)),
    );
    let mut target = Packages::default();
    target.packages.insert("same@1.0.0".into(), http_package("same", "sha512-same", None, None));
    target
        .packages
        .insert("changed@1.0.0".into(), http_package("changed", "sha512-new", None, None));
    target
        .packages
        .insert("malformed@1.0.0".into(), http_package("malformed", "sha512-ok", None, None));

    // Act: reuse digests and serialize to JSON.
    digest::reuse(&mut target, &existing);
    let rendered = target.to_json().unwrap();

    // Assert: only the matching valid digest carried over and serialized.
    assert_eq!(target.packages["same@1.0.0"].sha256, Some(valid_sha256.clone()));
    assert_eq!(target.packages["same@1.0.0"].size_bytes, Some(42));
    assert_eq!(target.packages["changed@1.0.0"].sha256, None);
    assert_eq!(target.packages["changed@1.0.0"].size_bytes, None);
    assert_eq!(target.packages["malformed@1.0.0"].sha256, None);
    assert!(rendered.contains(&format!("\"sha256\": \"{valid_sha256}\"")), "{rendered}");
    assert!(rendered.contains("\"size_bytes\": 42"), "{rendered}");
}

#[test]
fn reuse_file_package_is_ignored() {
    // Arrange: an existing lockfile recording a digest on a `file:` package.
    let valid_sha256 = "0123456789abcdef".repeat(4);
    let mut existing = Packages::default();
    existing.packages.insert(
        "local@1.0.0".into(),
        Package {
            url: "file:tarballs/local-1.0.0.tgz".into(),
            ..http_package("local", "sha512-same", Some(valid_sha256), Some(42))
        },
    );
    let mut target = Packages::default();
    target.packages.insert(
        "local@1.0.0".into(),
        Package {
            url: "file:tarballs/local-1.0.0.tgz".into(),
            ..http_package("local", "sha512-same", None, None)
        },
    );

    // Act: reuse digests.
    digest::reuse(&mut target, &existing);

    // Assert: `file:` packages never receive reused HTTP digests.
    assert_eq!(target.packages["local@1.0.0"].sha256, None);
    assert_eq!(target.packages["local@1.0.0"].size_bytes, None);
}

#[test]
fn check_lock_missing_http_digest_fails() {
    // Arrange: a lockfile JSON that matches package versions but omits `sha256` and `size_bytes`.
    let mut packages = Packages::default();
    packages.packages.insert("pkg@1.0.0".into(), http_package("pkg", "sha512-abc", None, None));
    let current = packages.to_json().unwrap();

    // Act: check the lockfile offline.
    let ok = digest::check_lock(&mut packages, &current).unwrap();

    // Assert: `--check` rejects lockfiles missing HTTP tarball digests.
    assert!(!ok);
}

#[test]
fn check_lock_complete_http_digest_passes() {
    // Arrange: a lockfile JSON carrying valid `sha256` and `size_bytes` for its HTTP package.
    let valid_sha256 = "0123456789abcdef".repeat(4);
    let mut recorded = Packages::default();
    recorded.packages.insert(
        "pkg@1.0.0".into(),
        http_package("pkg", "sha512-abc", Some(valid_sha256), Some(512)),
    );
    let current = recorded.to_json().unwrap();
    let mut fresh = Packages::default();
    fresh.packages.insert("pkg@1.0.0".into(), http_package("pkg", "sha512-abc", None, None));

    // Act: check the lockfile offline.
    let ok = digest::check_lock(&mut fresh, &current).unwrap();

    // Assert: `--check` reuses the valid digest and passes.
    assert!(ok);
}

#[test]
fn read_existing_corrupt_json_returns_none() {
    // Arrange: a merge-conflicted existing lockfile on disk.
    let directory = tempdir().unwrap();
    let path = directory.path().join("npm_lock.json");
    fs::write(&path, "<<<<<<< HEAD\n{}\n=======\n{}\n>>>>>>> branch\n").unwrap();

    // Act: read it as an optional digest cache.
    let existing = digest::read_existing(&path);

    // Assert: corrupt JSON is ignored instead of failing `lock` or `sync`.
    assert!(existing.is_none());
}

#[test]
fn is_http_matches_schemes_case_insensitively() {
    // Arrange: uppercase HTTP/HTTPS URLs alongside a local `file:` URL.
    let urls = [
        ("HTTPS://registry.npmjs.org/ms/-/ms-1.0.0.tgz", true),
        ("Http://registry.npmjs.org/ms/-/ms-1.0.0.tgz", true),
        ("file:tarballs/local-1.0.0.tgz", false),
    ];

    // Act: classify each URL.
    let results: Vec<_> = urls.iter().map(|(url, _)| digest::is_http(url)).collect();

    // Assert: both HTTP and HTTPS schemes match regardless of ASCII case.
    assert_eq!(results, urls.iter().map(|(_, expected)| *expected).collect::<Vec<_>>());
}
