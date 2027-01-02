//! `rolldown-npm add` resolves like npm, from a registry saved on disk.

mod archive;

use archive::tarball;
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use rolldown_npm::add::add;
use rolldown_npm::digest;
use rolldown_npm::packages::{Names, Package, Packages};
use rolldown_npm::registry::Registry;
use rolldown_npm::store;
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use std::cell::RefCell;
use std::fs;
use std::path::Path;
use tempfile::{TempDir, tempdir, tempdir_in};

/// A package holding only `manifest`, which every tarball in the registry is with `{}`.
fn manifest_tarball(manifest: &str) -> Vec<u8> {
    tarball(&[("package/package.json", manifest)])
}

/// Saves metadata for packages given as `(name, latest, {version: metadata})`.
fn registry(packages: &[(&str, &str, Value)]) -> (TempDir, Registry) {
    let directory = tempdir().unwrap();
    for (name, latest, versions) in packages {
        let mut versions = versions.clone();
        for (version, metadata) in versions.as_object_mut().unwrap() {
            metadata["dist"] = json!({"tarball": format!("{name}-{version}.tgz"), "integrity": sri_sha512(&manifest_tarball("{}"))});
        }
        let path = directory.path().join(format!("{name}.json"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let metadata =
            json!({"dist-tags": {"latest": latest, "next": "9.0.0"}, "versions": versions});
        fs::write(path, metadata.to_string()).unwrap();
    }
    let registry = Registry::new(directory.path().to_str().unwrap());
    (directory, registry)
}

fn react_registry() -> (TempDir, Registry) {
    registry(&[
        ("react", "19.1.0", json!({"18.3.0": {}, "19.0.0": {}, "19.1.0": {}, "20.0.0-beta": {}})),
        (
            "react-dom",
            "19.1.0",
            json!({
                "19.0.0": {"dependencies": {"scheduler": "^0.26.0"}, "peerDependencies": {"react": "^19.0.0"}},
                "19.1.0": {"dependencies": {"scheduler": "^0.26.0"}, "peerDependencies": {"react": "^19.0.0"}},
            }),
        ),
        ("scheduler", "0.27.0", json!({"0.26.0": {}, "0.26.1": {}, "0.27.0": {}})),
        ("ms", "3.0.0", json!({"2.1.3": {}, "3.0.0": {}})),
        ("@demo/clock", "1.2.0", json!({"1.2.0": {"dependencies": {"ms": "^2.1.0"}}})),
        ("native", "1.0.0", json!({"1.0.0": {"os": ["linux"], "cpu": ["x64"]}})),
        (
            "tool",
            "1.0.0",
            json!({"1.0.0": {
                "optionalDependencies": {"native": "1.0.0"},
                "peerDependencies": {"react": "*", "ms": "*"},
                "peerDependenciesMeta": {"ms": {"optional": true}},
            }}),
        ),
        ("loop-a", "1.0.0", json!({"1.0.0": {"dependencies": {"loop-b": "1"}}})),
        ("loop-b", "1.0.0", json!({"1.0.0": {"dependencies": {"loop-a": "1"}}})),
        ("aliased", "1.0.0", json!({"1.0.0": {"dependencies": {"old-ms": "npm:ms@2"}}})),
    ])
}

fn try_add(packages: &mut Packages, requests: &[&str]) -> anyhow::Result<()> {
    let (_directory, registry) = react_registry();
    let requests: Vec<_> = requests.iter().map(ToString::to_string).collect();
    add(packages, &registry, &requests, &|tarball| Ok(tarball.to_string()))
}

/// Adds each group of requests in turn, as separate commands would.
fn add_all(commands: &[&[&str]]) -> Packages {
    let mut packages = Packages::default();
    for requests in commands {
        try_add(&mut packages, requests).unwrap();
    }
    digest::populate(&mut packages, None, &|_| Ok(manifest_tarball("{}"))).unwrap();
    packages
}

#[test]
fn add_installs_dependencies_and_peers() {
    // Arrange, Act: add only the renderer.
    let packages = add_all(&[&["react-dom"]]);

    // Assert: its peer and dependency came along at the newest allowed versions.
    let deps = &packages.packages["react-dom@19.1.0"].deps;
    assert_eq!(json!(deps), json!({"react": "react@19.1.0", "scheduler": "scheduler@0.26.1"}));
    assert_eq!(json!(packages.direct), json!({"react-dom": "react-dom@19.1.0"}));
}

#[test]
fn add_reuses_present_version() {
    // Arrange, Act: pin an older `react` before adding its renderer.
    let packages = add_all(&[&["react@19.0.0"], &["react-dom"]]);

    // Assert: no second `react` was installed.
    assert_eq!(packages.packages["react-dom@19.1.0"].deps["react"], "react@19.0.0");
    assert!(!packages.packages.contains_key("react@19.1.0"));
}

#[test]
fn add_newer_default_moves_peers() {
    // Arrange, Act: upgrade `react` after its renderer was added.
    let packages = add_all(&[&["react@19.0.0", "react-dom"], &["react@19.1.0"]]);

    // Assert: the renderer follows, so a bundle still has one `react`.
    assert_eq!(packages.packages["react-dom@19.1.0"].deps["react"], "react@19.1.0");
}

#[test]
fn add_keeps_versions_side_by_side() {
    // Arrange, Act: use `ms` 3 while a scoped package needs `ms` 2.
    let packages = add_all(&[&["ms", "@demo/clock"]]);

    // Assert: each user is linked to the version it asked for.
    assert_eq!(packages.direct["ms"], "ms@3.0.0");
    assert_eq!(packages.packages["@demo/clock@1.2.0"].deps["ms"], "ms@2.1.3");
}

#[test]
fn add_skips_native_and_optional_peers() {
    // Arrange, Act: add a package with a native extra and an optional peer.
    let packages = add_all(&[&["tool"]]);

    // Assert: only the required peer was installed.
    assert_eq!(json!(packages.packages["tool@1.0.0"].deps), json!({"react": "react@19.1.0"}));
}

#[test]
fn add_accepts_cycles_aliases_and_ranges() {
    // Arrange, Act: add packages that depend on each other, rename a dependency, or use a range.
    let packages = add_all(&[&["loop-a", "aliased", "react@^18 || ^17"]]);

    // Assert: each resolved.
    assert_eq!(packages.packages["loop-b@1.0.0"].deps["loop-a"], "loop-a@1.0.0");
    assert_eq!(packages.transitive("loop-a@1.0.0"), ["loop-b@1.0.0"]);
    assert_eq!(packages.packages["aliased@1.0.0"].deps["old-ms"], "ms@2.1.3");
    assert_eq!(packages.direct["react"], "react@18.3.0");
}

#[test]
fn add_unknown_version_fails() {
    // Arrange, Act: ask for a version that was never published.
    let error = try_add(&mut Packages::default(), &["react@77"]).unwrap_err();

    // Assert: the request is named.
    assert_eq!(format!("{error:#}"), "react@77: no published version matches");
}

#[test]
fn write_makes_only_requested_packages_public() {
    // Arrange: a store with one requested package and its private dependencies.
    let packages = add_all(&[&["@demo/clock"]]);
    let directory = tempdir().unwrap();

    // Act: write it.
    store::write(directory.path(), "//npm", &packages).unwrap();

    // Assert: the scope has its own directory, and only the requested package is public.
    let read = |path: &str| fs::read_to_string(directory.path().join(path)).unwrap();
    let clock = read("scopes/demo/clock/1.2.0/BUILD");
    assert!(clock.contains(r#"visibility: ["PUBLIC"]"#), "{clock}");
    assert!(clock.contains(r#""//npm/ms/2.1.3:ms""#), "{clock}");
    assert!(read("ms/2.1.3/BUILD").contains(r#"visibility: ["//npm/..."]"#));
}

#[test]
fn write_removes_packages_that_are_gone() {
    // Arrange: a store that once held `react`, next to a file somebody wrote.
    let directory = tempdir().unwrap();
    store::write(directory.path(), "//npm", &add_all(&[&["react", "ms"]])).unwrap();
    fs::write(directory.path().join("ms/3.0.0/BUILD"), "# written by hand").unwrap();

    // Act: write a store without either package.
    store::write(directory.path(), "//npm", &add_all(&[&["scheduler"]])).unwrap();

    // Assert: only generated files were removed.
    assert!(!directory.path().join("react").exists());
    assert!(directory.path().join("ms/3.0.0/BUILD").exists());
    assert!(directory.path().join("scheduler/0.27.0/BUILD").exists());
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

fn sri_sha512(bytes: &[u8]) -> String {
    format!("sha512-{}", BASE64_STANDARD.encode(Sha512::digest(bytes)))
}

fn sri_sha256(bytes: &[u8]) -> String {
    format!("sha256-{}", BASE64_STANDARD.encode(Sha256::digest(bytes)))
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn write_http_package_renders_download_attributes() {
    // Arrange: a store with one HTTP package that nobody requested.
    let sha256 = "a".repeat(64);
    let package = http_package("ms", "sha512-abc", Some(sha256), Some(1234));
    let mut packages = Packages::default();
    packages.packages.insert("ms@1.0.0".into(), package);
    let directory = tempdir().unwrap();

    // Act: write the store.
    store::write(directory.path(), "//npm", &packages).unwrap();

    // Assert: the target has everything Weld needs to download the tarball, and no npm hash.
    assert_eq!(
        fs::read_to_string(directory.path().join("ms/1.0.0/BUILD")).unwrap(),
        r#"// Generated by rolldown-npm. Do not edit.

load("@weld_rules//rules/npm:defs.weld", npm)
load("@rules_rolldown//rules:defs.weld", rolldown)

npm.npm_package(
    name: "ms_pkg",
    pkg_name: "ms",
    version: "1.0.0",
    url: "https://registry.npmjs.org/ms/-/ms-1.0.0.tgz",
    sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    size_bytes: 1234,
    strip_prefix: "package",
    visibility: ["//npm/..."],
)

rolldown.rolldown_npm_lib(
    name: "ms",
    pkg: ":ms_pkg",
    visibility: ["//npm/..."],
)
"#
    );
}

#[test]
fn write_missing_digest_fails() {
    // Arrange: packages that lack one part of their digest, or whose directory is unsafe.
    let complete = http_package("ms", "", Some("a".repeat(64)), Some(1));
    let incomplete = [
        Package { sha256: None, ..complete.clone() },
        Package { size_bytes: None, ..complete.clone() },
        Package { strip_prefix: None, ..complete.clone() },
        Package { strip_prefix: Some("a\", b = \"".into()), ..complete.clone() },
        Package { strip_prefix: Some("../package".into()), ..complete },
    ];

    // Act: write a store for each.
    let errors = incomplete.map(|package| {
        let mut packages = Packages::default();
        packages.packages.insert("ms@1.0.0".into(), package);
        store::write(tempdir().unwrap().path(), "//npm", &packages).unwrap_err().to_string()
    });

    // Assert: each error names the package.
    assert_eq!(errors, ["ms@1.0.0 has no valid digest"; 5]);
}

#[test]
fn populate_partly_cached_fetches_only_new() {
    // Arrange: one cached package and two new ones, of which one is a local `file:` package.
    let cached_bytes = &manifest_tarball(r#"{"name": "cached"}"#);
    let fresh_bytes = &manifest_tarball("{}");
    let mut existing = Packages::default();
    existing.packages.insert(
        "cached@1.0.0".into(),
        http_package(
            "cached",
            &sri_sha512(cached_bytes),
            Some(hex_sha256(cached_bytes)),
            Some(cached_bytes.len() as u64),
        ),
    );
    let mut packages = Packages::default();
    packages.packages.insert(
        "cached@1.0.0".into(),
        http_package("cached", &sri_sha512(cached_bytes), None, None),
    );
    packages
        .packages
        .insert("fresh@1.0.0".into(), http_package("fresh", &sri_sha512(fresh_bytes), None, None));
    packages.packages.insert(
        "local@1.0.0".into(),
        Package {
            url: "file:registry/local-1.0.0.tgz".into(),
            ..http_package("local", &sri_sha512(fresh_bytes), None, None)
        },
    );
    let fetched = RefCell::new(Vec::new());

    // Act: populate digests against the fake fetcher.
    digest::populate(&mut packages, Some(&existing), &|url| {
        fetched.borrow_mut().push(url.to_string());
        Ok(fresh_bytes.to_vec())
    })
    .unwrap();

    // Assert: `cached` was reused, and both others were fetched.
    assert_eq!(
        *fetched.borrow(),
        ["https://registry.npmjs.org/fresh/-/fresh-1.0.0.tgz", "file:registry/local-1.0.0.tgz"]
    );
    assert_eq!(packages.packages["cached@1.0.0"].sha256, Some(hex_sha256(cached_bytes)));
    assert_eq!(packages.packages["cached@1.0.0"].size_bytes, Some(cached_bytes.len() as u64));
    assert_eq!(packages.packages["fresh@1.0.0"].sha256, Some(hex_sha256(fresh_bytes)));
    assert_eq!(packages.packages["fresh@1.0.0"].size_bytes, Some(fresh_bytes.len() as u64));
    assert_eq!(packages.packages["local@1.0.0"].sha256, Some(hex_sha256(fresh_bytes)));
}

#[test]
fn populate_integrity_mismatch_fails() {
    // Arrange: an HTTP package whose downloaded bytes do not match its integrity hash.
    let mut packages = Packages::default();
    packages
        .packages
        .insert("bad@1.0.0".into(), http_package("bad", &sri_sha512(b"expected"), None, None));

    // Act: populate with tampered bytes.
    let error = digest::populate(&mut packages, None, &|_| Ok(b"tampered".to_vec())).unwrap_err();

    // Assert: verification fails before recording a digest.
    assert!(format!("{error:#}").contains("integrity mismatch"), "{error:#}");
    assert_eq!(packages.packages["bad@1.0.0"].sha256, None);
}

#[test]
fn populate_malformed_existing_sha256_recomputes() {
    // Arrange: a package already carrying a malformed `sha256` and a `size_bytes`.
    let bytes = &manifest_tarball("{}");
    let mut packages = Packages::default();
    packages.packages.insert(
        "pkg@1.0.0".into(),
        http_package("pkg", &sri_sha512(bytes), Some("not-valid-hex".into()), Some(1)),
    );

    // Act: populate digests.
    digest::populate(&mut packages, None, &|_| Ok(bytes.to_vec())).unwrap();

    // Assert: the malformed digest was replaced with the verified hash and length.
    assert_eq!(packages.packages["pkg@1.0.0"].sha256, Some(hex_sha256(bytes)));
    assert_eq!(packages.packages["pkg@1.0.0"].size_bytes, Some(bytes.len() as u64));
}

#[test]
fn populate_duplicate_url_and_integrity_downloads_once() {
    // Arrange: two peer-dependency copies pointing at the same tarball URL and integrity hash.
    let bytes = &manifest_tarball("{}");
    let integrity = sri_sha512(bytes);
    let mut packages = Packages::default();
    packages.packages.insert("pkg@1.0.0(a@1)".into(), http_package("pkg", &integrity, None, None));
    packages.packages.insert("pkg@1.0.0(b@2)".into(), http_package("pkg", &integrity, None, None));
    let fetches = RefCell::new(0usize);

    // Act: populate digests.
    digest::populate(&mut packages, None, &|_| {
        *fetches.borrow_mut() += 1;
        Ok(bytes.to_vec())
    })
    .unwrap();

    // Assert: the tarball was fetched only once and both entries got its digest.
    assert_eq!(*fetches.borrow(), 1);
    assert_eq!(packages.packages["pkg@1.0.0(a@1)"].sha256, Some(hex_sha256(bytes)));
    assert_eq!(packages.packages["pkg@1.0.0(b@2)"].sha256, Some(hex_sha256(bytes)));
}

#[test]
fn compute_multi_entry_sri_strongest_match_passes() {
    // Arrange: an SRI string with a non-matching sha256 and a matching sha512.
    let bytes = &manifest_tarball("{}");
    let integrity = format!("{} {}", sri_sha256(b"other"), sri_sha512(bytes));

    // Act: compute and verify the digest.
    let digest = digest::compute(bytes, &integrity).unwrap();

    // Assert: the strongest algorithm (`sha512`) matched.
    assert_eq!(digest.sha256, hex_sha256(bytes));
    assert_eq!(digest.size_bytes, bytes.len() as u64);
}

#[test]
fn compute_multi_entry_sri_strongest_mismatch_fails() {
    // Arrange: an SRI string with a valid sha256 alongside a mismatched sha512.
    let bytes = &manifest_tarball("{}");
    let integrity = format!("{} {}", sri_sha256(bytes), sri_sha512(b"tampered"));

    // Act: compute and verify the digest.
    let error = digest::compute(bytes, &integrity).unwrap_err();

    // Assert: W3C SRI rejects the payload because the strongest algorithm (`sha512`) did not match.
    assert!(format!("{error:#}").contains("integrity mismatch"), "{error:#}");
}

#[test]
fn compute_sri_options_and_unpadded_base64_passes() {
    // Arrange: an SRI string with unpadded base64, a `?options` suffix, and a sibling wrong entry.
    let bytes = &manifest_tarball("{}");
    let unpadded = BASE64_STANDARD_NO_PAD.encode(Sha512::digest(bytes));
    let integrity = format!("{} SHA512-{unpadded}?ct=application/octet-stream", sri_sha512(b"old"));

    // Act: compute and verify the digest.
    let digest = digest::compute(bytes, &integrity).unwrap();

    // Assert: options are stripped, unpadded base64 decodes, and any strongest-group match passes.
    assert_eq!(digest.sha256, hex_sha256(bytes));
    assert_eq!(digest.size_bytes, bytes.len() as u64);
}

#[test]
fn compute_supported_layouts_records_strip_prefix() {
    // Arrange: packages in various directories, with files that must not count as their manifest.
    let layouts: [(&[&str], &str); 8] = [
        (&["package/package.json", "package/cjs/package.json"], "package"),
        (&["stray", "react/cjs/package.json", "react/package.json"], "react"),
        (&["./package/index.js", "./package/package.json"], "./package"),
        (&["package.json", "index.js"], ""),
        (&["./package.json", "./index.js"], ""),
        (&["package.json", "cjs/package.json", "esm/package.json"], ""),
        (&["./package.json", "./cjs/package.json"], ""),
        (&["foo/package.json/", "package/package.json"], "package"),
    ];

    // Act: compute the digest of each.
    let prefixes = layouts.map(|(paths, _)| try_strip_prefix(paths).unwrap());

    // Assert: each names the directory as the tarball spells it.
    assert_eq!(prefixes, layouts.map(|(_, prefix)| prefix));
}

#[test]
fn compute_ambiguous_or_unsafe_layouts_fails() {
    // Arrange: tarballs whose package is missing, ambiguous, or in a directory that is unsafe to use.
    let layouts: [(&[&str], &str); 15] = [
        (&["package/index.js"], "no top-level directory has"),
        (&["foo/package.json/"], "no top-level directory has"),
        (&["package/cjs/package.json"], "no top-level directory has"),
        (&["a/package.json", "b/package.json"], "in several places"),
        (&["./package/package.json", "package/package.json"], "in several places"),
        (&["package/package.json", "./package/index.js"], "is not spelled like"),
        (&["./package/package.json", "package/index.js"], "is not spelled like"),
        (&["package/./package.json"], "unusual path"),
        (&["././package/package.json"], "unusual path"),
        (&["../package/package.json"], "unusual path"),
        (&["/package.json"], "unusual path"),
        (&["-rf/package.json"], "cannot unpack"),
        (&["pack*/package.json"], "cannot unpack"),
        (&["pack\"age/package.json"], "cannot unpack"),
        (&["pack\nage/package.json"], "cannot unpack"),
    ];

    // Act: compute the digest of each.
    let errors = layouts.map(|(paths, _)| try_strip_prefix(paths).unwrap_err().to_string());

    // Assert: each error explains the problem.
    for (error, (paths, expected)) in errors.iter().zip(layouts) {
        assert!(error.contains(expected), "{paths:?}: {error}");
    }
}

#[test]
fn compute_corrupt_gzip_fails() {
    // Arrange: a tarball that was cut off, with the matching npm hash.
    let mut bytes = manifest_tarball("{}");
    bytes.truncate(bytes.len() / 2);

    // Act: compute the digest.
    let result = digest::compute(&bytes, &sri_sha512(&bytes));

    // Assert: it is not recorded.
    assert!(result.is_err());
}

#[test]
fn populate_missing_strip_prefix_fetches_again() {
    // Arrange: a digest from before `strip_prefix` was recorded, both in place and to be reused.
    let bytes = tarball(&[("react/package.json", "{}")]);
    let complete = http_package("react", &sri_sha512(&bytes), Some(hex_sha256(&bytes)), Some(1));
    let mut packages = Packages::default();
    let package = Package { strip_prefix: None, ..complete };
    packages.packages.insert("react@1.0.0".into(), package);
    let existing: Packages = serde_json::from_str(&packages.to_json().unwrap()).unwrap();

    // Act: populate digests.
    digest::populate(&mut packages, Some(&existing), &|_| Ok(bytes.clone())).unwrap();

    // Assert: the tarball was looked at again.
    assert_eq!(packages.packages["react@1.0.0"].strip_prefix.as_deref(), Some("react"));
}

#[test]
fn write_unusual_strip_prefix_renders_it() {
    // Arrange: one package in a directory of its own name, and one without any.
    let mut packages = Packages::default();
    for (name, strip_prefix) in [("react", "react"), ("flat", "")] {
        let package = http_package(name, "", Some("a".repeat(64)), Some(1));
        let package = Package { strip_prefix: Some(strip_prefix.into()), ..package };
        packages.packages.insert(format!("{name}@1.0.0"), package);
    }
    let directory = tempdir().unwrap();

    // Act: write the store.
    store::write(directory.path(), "//npm", &packages).unwrap();

    // Assert: the directory is stripped if there is one.
    let [react, flat] = ["react", "flat"]
        .map(|name| fs::read_to_string(directory.path().join(name).join("1.0.0/BUILD")).unwrap());
    assert!(react.contains("    strip_prefix: \"react\",\n"), "{react}");
    assert!(!flat.contains("strip_prefix"), "{flat}");
}

#[test]
fn write_shared_local_tarball_lists_it_once() {
    // Arrange: two copies of a package that differ only in their peers.
    let package = http_package("ms", "", Some("a".repeat(64)), Some(1));
    let package = Package { url: "file:registry/ms.tgz".into(), ..package };
    let mut packages = Packages::default();
    packages.packages.insert("ms@1.0.0".into(), package.clone());
    packages.packages.insert("ms@1.0.0_copy".into(), package);
    let directory = tempdir().unwrap();

    // Act: write the store.
    store::write(directory.path(), "//npm", &packages).unwrap();

    // Assert: the tarball has one target.
    let build = fs::read_to_string(directory.path().join("BUILD")).unwrap();
    assert_eq!(build.matches("registry/ms.tgz").count(), 1, "{build}");
}

#[test]
fn store_label_normalizes_relative_dirs_and_rejects_repo_root() {
    // Arrange: a workspace outside the repo checkout so `../../..` escapes any root `BUILD`.
    let workspace = tempdir_in("/tmp").unwrap();
    let root = workspace.path();
    fs::write(root.join("BUILD"), "repo(name: \"test\")\n").unwrap();
    let nested = root.join("a/b");
    fs::create_dir_all(&nested).unwrap();

    // Act: resolve legal relative paths and repo-root / escaping paths.
    let parent_npm = store::label(&nested, Path::new("../npm")).unwrap();
    let dot_sub = store::label(&root.join("a"), Path::new(".")).unwrap();
    let repo_root_dot = store::label(root, Path::new(".")).unwrap_err();
    let repo_root_parent = store::label(&nested, Path::new("../..")).unwrap_err();
    let outside = store::label(&nested, Path::new("../../..")).unwrap_err();

    // Assert: relative paths normalize cleanly and repo-root/escaping paths fail clearly.
    assert_eq!(parent_npm, "//a/npm");
    assert_eq!(dot_sub, "//a");
    assert!(repo_root_dot.to_string().contains("cannot be at the repo root"), "{repo_root_dot}");
    assert!(
        repo_root_parent.to_string().contains("cannot be at the repo root"),
        "{repo_root_parent}"
    );
    assert!(outside.to_string().contains("no repository root BUILD above the store"), "{outside}");
}

/// The directory recorded for a tarball with empty files at `paths`.
fn try_strip_prefix(paths: &[&str]) -> anyhow::Result<String> {
    let files: Vec<_> = paths.iter().map(|path| (*path, "")).collect();
    let bytes = tarball(&files);
    Ok(digest::compute(&bytes, &sri_sha512(&bytes))?.strip_prefix)
}
