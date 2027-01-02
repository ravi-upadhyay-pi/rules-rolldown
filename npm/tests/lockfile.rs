//! Lockfiles become package lists, whose tarballs are recorded only when their hash matches.

mod archive;

use archive::tarball;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use flate2::read::GzDecoder;
use rolldown_npm::digest;
use rolldown_npm::lockfile;
use rolldown_npm::packages::{Names, Package, Packages};
use rules_rolldown::manifest::Mode;
use serde_json::json;
use sha2::{Digest, Sha512};
use std::fs;
use std::path::Path;
use tar::Archive;
use tempfile::tempdir;
use test_support::{Form, Project, execute};

/// Writes an npm-style tarball and returns its integrity hash.
fn write_tarball(path: &Path, files: &[(&str, &str)]) -> String {
    let files: Vec<_> =
        files.iter().map(|(name, code)| (format!("package/{name}"), *code)).collect();
    let files: Vec<_> = files.iter().map(|(name, code)| (name.as_str(), *code)).collect();
    let bytes = tarball(&files);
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
fn install_and_run(directory: &Path, lock: &mut Packages) -> Vec<String> {
    digest::populate(lock, None, &|url| digest::fetch(directory, url)).unwrap();
    let mut project = Project::new();
    for (key, package) in &lock.packages {
        let bytes = digest::fetch(directory, &package.url).unwrap();
        let out = project.root().join("npm").join(key);
        Archive::new(GzDecoder::new(bytes.as_slice())).unpack(out).unwrap();
        let directory = format!("npm/{key}/{}", package.strip_prefix.as_ref().unwrap());
        project.packages.push(json!({
            "id": key, "name": package.name, "directory": directory, "deps": package.deps,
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
    let mut lock = lockfile::read(&path).unwrap();
    let logs = install_and_run(directory.path(), &mut lock);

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
    let mut lock = lockfile::read(&path).unwrap();
    let logs = install_and_run(directory.path(), &mut lock);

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
fn populate_changed_tarball_fails() {
    // Arrange: a lockfile entry for a local tarball that was replaced afterwards.
    let directory = tempdir().unwrap();
    let tarball = directory.path().join("pkg.tgz");
    let integrity = write_tarball(&tarball, &[("package.json", "{}")]);
    write_tarball(&tarball, &[("package.json", r#"{"changed": true}"#)]);
    let mut packages = Packages::default();
    let package = http_package("pkg", &integrity, None, None);
    packages.packages.insert("pkg@1.0.0".into(), Package { url: "file:pkg.tgz".into(), ..package });

    // Act: compute its digest.
    let fetch = |url: &str| digest::fetch(directory.path(), url);
    let error = digest::populate(&mut packages, None, &fetch).unwrap_err();

    // Assert: the npm hash caught the change.
    assert!(format!("{error:#}").contains("integrity mismatch"), "{error:#}");
}

/// The URL of a tarball at `file` after moving its package list between two directories.
fn try_rebase(file: &str, from: &str, to: &str) -> anyhow::Result<String> {
    let package = http_package("pkg", "sha512-abc", None, None);
    let mut packages = Packages::default();
    packages
        .packages
        .insert("pkg@1.0.0".into(), Package { url: format!("file:{file}"), ..package });
    lockfile::rebase_files(&mut packages, Path::new(from), Path::new(to))?;
    Ok(packages.packages["pkg@1.0.0"].url.clone())
}

#[test]
fn rebase_files_same_directory_keeps_url() {
    // Arrange: a lockfile and an output next to each other, spelled differently.
    let directories = [("", ""), ("sub", "./sub"), ("sub", "other/../sub")];

    // Act: rebase the same tarball for each pair.
    let urls = directories.map(|(from, to)| try_rebase("vendor/pkg.tgz", from, to).unwrap());

    // Assert: the URL stays as it was.
    assert_eq!(urls, ["file:vendor/pkg.tgz"; 3]);
}

#[test]
fn rebase_files_nested_lockfile_adds_its_directory() {
    // Arrange: a lockfile below the output, which also names a tarball beside its own directory.
    let files = ["vendor/pkg.tgz", "../vendor/pkg.tgz"];

    // Act: rebase both.
    let urls = files.map(|file| try_rebase(file, "sub", "").unwrap());

    // Assert: both are relative to the output.
    assert_eq!(urls, ["file:sub/vendor/pkg.tgz", "file:vendor/pkg.tgz"]);
}

#[test]
fn rebase_files_outside_output_directory_fails() {
    // Arrange: an output below the lockfile.
    let output = "sub";

    // Act: rebase a tarball next to the lockfile.
    let error = try_rebase("vendor/pkg.tgz", "", output).unwrap_err().to_string();

    // Assert: the package is named, as a build file there could not use its tarball.
    assert!(error.contains("pkg@1.0.0") && error.contains("is outside of"), "{error}");
}

#[test]
fn rebase_files_remote_package_keeps_url() {
    // Arrange: a package from the registry.
    let package = http_package("pkg", "sha512-abc", None, None);
    let url = package.url.clone();
    let mut packages = Packages::default();
    packages.packages.insert("pkg@1.0.0".into(), package);

    // Act: rebase between unrelated directories.
    lockfile::rebase_files(&mut packages, Path::new("a"), Path::new("b")).unwrap();

    // Assert: the URL stays as it was.
    assert_eq!(packages.packages["pkg@1.0.0"].url, url);
}

fn http_package(
    name: &str,
    integrity: &str,
    sha256: Option<String>,
    size_bytes: Option<u64>,
) -> Package {
    Package {
        name: name.into(),
        version: "1.0.0".into(),
        integrity: integrity.into(),
        strip_prefix: sha256.as_ref().map(|_| "package".into()),
        sha256,
        size_bytes,
        url: format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),
        deps: Names::new(),
        peers: Names::new(),
    }
}

#[test]
fn reuse_matching_digest_carries_over() {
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
fn check_lock_missing_digest_fails() {
    // Arrange: a lockfile JSON that matches package versions but omits `sha256` and `size_bytes`.
    let mut packages = Packages::default();
    packages.packages.insert("pkg@1.0.0".into(), http_package("pkg", "sha512-abc", None, None));
    let current = packages.to_json().unwrap();

    // Act: check the lockfile offline.
    let ok = digest::check_lock(&mut packages, &current).unwrap();

    // Assert: `--check` rejects lockfiles missing tarball digests.
    assert!(!ok);
}

#[test]
fn check_lock_missing_strip_prefix_fails() {
    // Arrange: a lockfile written before `strip_prefix` was recorded.
    let sha256 = "0123456789abcdef".repeat(4);
    let mut recorded = Packages::default();
    let package = http_package("pkg", "sha512-abc", Some(sha256), Some(512));
    let package = Package { strip_prefix: None, ..package };
    recorded.packages.insert("pkg@1.0.0".into(), package);
    let current = recorded.to_json().unwrap();
    let mut fresh = Packages::default();
    fresh.packages.insert("pkg@1.0.0".into(), http_package("pkg", "sha512-abc", None, None));

    // Act: check the lockfile offline.
    let ok = digest::check_lock(&mut fresh, &current).unwrap();

    // Assert: it has to be written again.
    assert!(!ok);
}

#[test]
fn reuse_malformed_strip_prefix_is_ignored() {
    // Arrange: an existing lockfile whose directory was edited by hand.
    let sha256 = "0123456789abcdef".repeat(4);
    let package = http_package("pkg", "sha512-abc", Some(sha256), Some(512));
    let package = Package { strip_prefix: Some("a/b".into()), ..package };
    let mut existing = Packages::default();
    existing.packages.insert("pkg@1.0.0".into(), package);
    let mut target = Packages::default();
    target.packages.insert("pkg@1.0.0".into(), http_package("pkg", "sha512-abc", None, None));

    // Act: reuse digests.
    digest::reuse(&mut target, &existing);

    // Assert: no part of that digest was carried over.
    assert_eq!(target.packages["pkg@1.0.0"].sha256, None);
    assert_eq!(target.packages["pkg@1.0.0"].strip_prefix, None);
}

#[test]
fn check_lock_complete_digest_passes() {
    // Arrange: a lockfile JSON carrying valid `sha256` and `size_bytes` for its package.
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
fn read_pnpm_lock_prunes_unreachable_native_optional_snapshots() {
    // Arrange: a real pnpm v9 lockfile with native optional deps (direct and nested) that carry
    // their own helper dep, alongside a non-native optional dep and required transitive dep.
    let directory = tempdir().unwrap();
    let path = directory.path().join("pnpm-lock.yaml");
    let text = r#"lockfileVersion: '9.0'

importers:

  .:
    dependencies:
      esbuild:
        specifier: ^0.25.0
        version: 0.25.0
    optionalDependencies:
      fsevents:
        specifier: ^2.3.3
        version: 2.3.3

packages:

  esbuild@0.25.0:
    resolution: {integrity: sha512-esbuild}

  '@esbuild/linux-x64@0.25.0':
    resolution: {integrity: sha512-linux}
    cpu: [x64]
    os: [linux]

  fsevents@2.3.3:
    resolution: {integrity: sha512-darwin}
    os: [darwin]

  native-helper@1.0.0:
    resolution: {integrity: sha512-native-helper}

  helper@1.0.0:
    resolution: {integrity: sha512-helper}

  opt-js@1.0.0:
    resolution: {integrity: sha512-opt-js}

  opt-sub@1.0.0:
    resolution: {integrity: sha512-opt-sub}

snapshots:

  esbuild@0.25.0:
    dependencies:
      helper: 1.0.0
    optionalDependencies:
      '@esbuild/linux-x64': 0.25.0
      opt-js: 1.0.0

  '@esbuild/linux-x64@0.25.0':
    dependencies:
      native-helper: 1.0.0

  fsevents@2.3.3: {}

  native-helper@1.0.0: {}

  helper@1.0.0: {}

  opt-js@1.0.0:
    dependencies:
      opt-sub: 1.0.0

  opt-sub@1.0.0: {}
"#;
    fs::write(&path, text).unwrap();

    // Act: read the lockfile.
    let lock = lockfile::read(&path).unwrap();

    // Assert: only reachable non-native packages remain, including legitimate transitives.
    let keys: Vec<_> = lock.packages.keys().map(String::as_str).collect();
    assert_eq!(lock.direct.keys().collect::<Vec<_>>(), ["esbuild"]);
    assert_eq!(keys, ["esbuild@0.25.0", "helper@1.0.0", "opt-js@1.0.0", "opt-sub@1.0.0"]);
}

#[test]
fn read_package_lock_prunes_unreachable_native_optional_chains() {
    // Arrange: a package-lock where a native optional dep pulls in a non-native helper that
    // requires a native dep, alongside an orphan helper and reachable required/optional packages.
    let directory = tempdir().unwrap();
    let path = directory.path().join("package-lock.json");
    let text = json!({
        "name": "root",
        "lockfileVersion": 3,
        "requires": true,
        "packages": {
            "": {
                "dependencies": {"app": "1.0.0"},
                "optionalDependencies": {"native-opt": "1.0.0"},
            },
            "node_modules/app": {
                "version": "1.0.0",
                "integrity": "sha512-app",
                "dependencies": {"shared": "1.0.0"},
                "optionalDependencies": {"opt-js": "1.0.0", "native-sub": "1.0.0"},
            },
            "node_modules/shared": {
                "version": "1.0.0",
                "integrity": "sha512-shared",
            },
            "node_modules/opt-js": {
                "version": "1.0.0",
                "integrity": "sha512-opt-js",
                "dependencies": {"opt-sub": "1.0.0"},
            },
            "node_modules/opt-sub": {
                "version": "1.0.0",
                "integrity": "sha512-opt-sub",
            },
            "node_modules/native-opt": {
                "version": "1.0.0",
                "optional": true,
                "os": ["darwin"],
                "dependencies": {"native-helper": "1.0.0", "shared": "1.0.0"},
            },
            "node_modules/native-helper": {
                "version": "1.0.0",
                "optional": true,
                "integrity": "sha512-native-helper",
                "dependencies": {"native-leaf": "1.0.0"},
            },
            "node_modules/native-leaf": {
                "version": "1.0.0",
                "optional": true,
                "os": ["darwin"],
            },
            "node_modules/native-sub": {
                "version": "1.0.0",
                "optional": true,
                "cpu": ["arm64"],
            },
            "node_modules/orphan": {
                "version": "1.0.0",
                "integrity": "sha512-orphan",
            },
        },
    });
    fs::write(&path, text.to_string()).unwrap();

    // Act: read the lockfile.
    let lock = lockfile::read(&path).unwrap();

    // Assert: unreachable helpers and orphans are pruned without crashing on native-leaf.
    let keys: Vec<_> = lock.packages.keys().map(String::as_str).collect();
    assert_eq!(lock.direct.keys().collect::<Vec<_>>(), ["app"]);
    assert_eq!(keys, ["app@1.0.0", "opt-js@1.0.0", "opt-sub@1.0.0", "shared@1.0.0"]);
}

#[test]
fn read_package_lock_reachable_missing_dependency_fails() {
    // Arrange: a reachable package whose required dependency is a native-only package.
    let directory = tempdir().unwrap();
    let path = directory.path().join("package-lock.json");
    let text = json!({
        "name": "root",
        "lockfileVersion": 3,
        "requires": true,
        "packages": {
            "": {"dependencies": {"app": "1.0.0"}},
            "node_modules/app": {
                "version": "1.0.0",
                "integrity": "sha512-app",
                "dependencies": {"native-only": "1.0.0"},
            },
            "node_modules/native-only": {
                "version": "1.0.0",
                "os": ["linux"],
            },
        },
    });
    fs::write(&path, text.to_string()).unwrap();

    // Act: read the lockfile.
    let error = lockfile::read(&path).unwrap_err();

    // Assert: missing required dependencies on reachable packages still fail clearly.
    assert!(format!("{error:#}").contains("dependency `native-only` is missing"), "{error:#}");
}

#[test]
fn read_pnpm_lock_normalizes_url_tarball_keys_preserving_identity() {
    // Arrange: a pnpm lockfile with two distinct URL tarballs that collapse under simple replacement,
    // plus a third tarball URL whose key is used as a dependency.
    let directory = tempdir().unwrap();
    let path = directory.path().join("pnpm-lock.yaml");
    let text = r#"lockfileVersion: '9.0'

importers:

  .:
    dependencies:
      app:
        specifier: 1.0.0
        version: 1.0.0
      slash-pkg:
        specifier: npm:foo@https://example.com/a/foo.tgz
        version: foo@https://example.com/a/foo.tgz
      underscore-pkg:
        specifier: npm:foo@https://example.com/a_foo.tgz
        version: foo@https://example.com/a_foo.tgz

packages:

  app@1.0.0:
    resolution: {integrity: sha512-app}

  foo@https://example.com/a/foo.tgz:
    resolution: {integrity: sha512-slash, tarball: https://example.com/a/foo.tgz}

  foo@https://example.com/a_foo.tgz:
    resolution: {integrity: sha512-under, tarball: https://example.com/a_foo.tgz}

  foo@https://example.com/foo.tgz:
    resolution: {integrity: sha512-foo, tarball: https://example.com/foo.tgz}

snapshots:

  app@1.0.0:
    dependencies:
      foo: https://example.com/foo.tgz

  foo@https://example.com/a/foo.tgz: {}

  foo@https://example.com/a_foo.tgz: {}

  foo@https://example.com/foo.tgz: {}
"#;
    fs::write(&path, text).unwrap();

    // Act: read the lockfile.
    let lock = lockfile::read(&path).unwrap();

    // Assert: keys contain no slashes or colons, stay distinct, and preserve package URLs.
    let slash_key = &lock.direct["slash-pkg"];
    let underscore_key = &lock.direct["underscore-pkg"];
    let foo_key = &lock.packages[&lock.direct["app"]].deps["foo"];
    for key in [slash_key, underscore_key, foo_key] {
        assert!(!key.contains("//") && !key.contains('/') && !key.contains(':'), "{key}");
        assert!(key.starts_with("foo@"), "{key}");
    }
    assert_ne!(slash_key, underscore_key);
    assert_eq!(lock.packages[slash_key].url, "https://example.com/a/foo.tgz");
    assert_eq!(lock.packages[underscore_key].url, "https://example.com/a_foo.tgz");
    assert_eq!(lock.packages[foo_key].url, "https://example.com/foo.tgz");
}
