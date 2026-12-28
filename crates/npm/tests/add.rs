//! `rolldown-npm add` resolves like npm, from a registry saved on disk.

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
use tempfile::{TempDir, tempdir};

/// Saves metadata for packages given as `(name, latest, {version: metadata})`.
fn registry(packages: &[(&str, &str, Value)]) -> (TempDir, Registry) {
    let directory = tempdir().unwrap();
    for (name, latest, versions) in packages {
        let mut versions = versions.clone();
        for (version, metadata) in versions.as_object_mut().unwrap() {
            metadata["dist"] =
                json!({"tarball": format!("{name}-{version}.tgz"), "integrity": "sha512-x"});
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

    // Assert: the scope has its own directory, and `ms` has no public alias.
    let read = |path: &str| fs::read_to_string(directory.path().join(path)).unwrap();
    assert!(
        read("scopes/demo/clock/BUILD.bazel")
            .contains(r#"package = "//npm/scopes/demo/clock/1.2.0:1.2.0""#)
    );
    assert!(
        read("scopes/demo/clock/1.2.0/BUILD.bazel").contains(r#""ms": "//npm/ms/2.1.3:2.1.3""#)
    );
    assert!(read("ms/2.1.3/BUILD.bazel").contains(r#"visibility = ["//npm:__subpackages__"]"#));
    assert!(!directory.path().join("ms/BUILD.bazel").exists());
}

#[test]
fn write_removes_packages_that_are_gone() {
    // Arrange: a store that once held `react`, next to a file somebody wrote.
    let directory = tempdir().unwrap();
    store::write(directory.path(), "//npm", &add_all(&[&["react", "ms"]])).unwrap();
    fs::write(directory.path().join("ms/BUCK"), "# written by hand").unwrap();

    // Act: write a store without either package.
    store::write(directory.path(), "//npm", &add_all(&[&["scheduler"]])).unwrap();

    // Assert: only generated files were removed.
    assert!(!directory.path().join("react").exists());
    assert!(directory.path().join("ms/BUCK").exists());
    assert!(directory.path().join("scheduler/0.27.0/BUILD.bazel").exists());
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
fn write_emits_sha256_and_size_bytes_in_buck_for_http_packages() {
    // Arrange: a store with one HTTP package carrying sha256 + size_bytes and one legacy package.
    let mut packages = Packages::default();
    let sha256 = "a".repeat(64);
    packages.packages.insert(
        "ms@1.0.0".into(),
        http_package("ms", "sha512-abc", Some(sha256.clone()), Some(1234)),
    );
    packages.packages.insert("legacy@1.0.0".into(), http_package("legacy", "sha512-def", None, None));
    let directory = tempdir().unwrap();

    // Act: write the store.
    store::write(directory.path(), "//npm", &packages).unwrap();

    // Assert: Buck2 emits sha256 + size_bytes only when set; Bazel BUILD.bazel never emits them.
    let buck = fs::read_to_string(directory.path().join("ms/1.0.0/BUCK")).unwrap();
    assert!(buck.contains(&format!("    sha256 = \"{sha256}\",\n")), "{buck}");
    assert!(buck.contains("    size_bytes = 1234,\n"), "{buck}");
    assert!(
        buck.contains("    url = \"https://registry.npmjs.org/ms/-/ms-1.0.0.tgz\",\n"),
        "{buck}"
    );
    let bazel = fs::read_to_string(directory.path().join("ms/1.0.0/BUILD.bazel")).unwrap();
    assert!(!bazel.contains("sha256"), "{bazel}");
    assert!(!bazel.contains("size_bytes"), "{bazel}");
    let legacy_buck = fs::read_to_string(directory.path().join("legacy/1.0.0/BUCK")).unwrap();
    assert!(!legacy_buck.contains("sha256"), "{legacy_buck}");
    assert!(!legacy_buck.contains("size_bytes"), "{legacy_buck}");
}

#[test]
fn write_omits_orphan_and_malformed_size_bytes_in_buck() {
    // Arrange: one HTTP package with `size_bytes` but no `sha256`, and one with malformed `sha256`.
    let mut packages = Packages::default();
    packages.packages.insert("orphan@1.0.0".into(), http_package("orphan", "sha512-a", None, Some(99)));
    packages.packages.insert(
        "bad@1.0.0".into(),
        http_package("bad", "sha512-b", Some("not-a-hex-sha256".into()), Some(88)),
    );
    let directory = tempdir().unwrap();

    // Act: write the store.
    store::write(directory.path(), "//npm", &packages).unwrap();

    // Assert: Buck2 emits neither `sha256` nor `size_bytes` for either package.
    let orphan_buck = fs::read_to_string(directory.path().join("orphan/1.0.0/BUCK")).unwrap();
    assert!(!orphan_buck.contains("sha256"), "{orphan_buck}");
    assert!(!orphan_buck.contains("size_bytes"), "{orphan_buck}");
    let bad_buck = fs::read_to_string(directory.path().join("bad/1.0.0/BUCK")).unwrap();
    assert!(!bad_buck.contains("sha256"), "{bad_buck}");
    assert!(!bad_buck.contains("size_bytes"), "{bad_buck}");
}

#[test]
fn populate_reuses_cached_fetches_new_and_skips_local() {
    // Arrange: one cached HTTP package, one new HTTP package, and one local `file:` package.
    let cached_bytes = b"cached-tarball";
    let fresh_bytes = b"fresh-tarball-bytes";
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
    packages
        .packages
        .insert("cached@1.0.0".into(), http_package("cached", &sri_sha512(cached_bytes), None, None));
    packages
        .packages
        .insert("fresh@1.0.0".into(), http_package("fresh", &sri_sha512(fresh_bytes), None, None));
    packages.packages.insert(
        "local@1.0.0".into(),
        Package {
            url: "file:registry/local-1.0.0.tgz".into(),
            ..http_package("local", "sha512-unused", None, None)
        },
    );
    let fetched = RefCell::new(Vec::new());

    // Act: populate digests against the fake fetcher.
    digest::populate(&mut packages, Some(&existing), &|url| {
        fetched.borrow_mut().push(url.to_string());
        Ok(fresh_bytes.to_vec())
    })
    .unwrap();

    // Assert: only `fresh` was fetched; `cached` was reused and `local` was untouched.
    assert_eq!(*fetched.borrow(), vec!["https://registry.npmjs.org/fresh/-/fresh-1.0.0.tgz"]);
    assert_eq!(packages.packages["cached@1.0.0"].sha256, Some(hex_sha256(cached_bytes)));
    assert_eq!(packages.packages["cached@1.0.0"].size_bytes, Some(cached_bytes.len() as u64));
    assert_eq!(packages.packages["fresh@1.0.0"].sha256, Some(hex_sha256(fresh_bytes)));
    assert_eq!(packages.packages["fresh@1.0.0"].size_bytes, Some(fresh_bytes.len() as u64));
    assert_eq!(packages.packages["local@1.0.0"].sha256, None);
    assert_eq!(packages.packages["local@1.0.0"].size_bytes, None);
}

#[test]
fn populate_integrity_mismatch_fails() {
    // Arrange: an HTTP package whose downloaded bytes do not match its integrity hash.
    let mut packages = Packages::default();
    packages.packages.insert(
        "bad@1.0.0".into(),
        http_package("bad", &sri_sha512(b"expected"), None, None),
    );

    // Act: populate with tampered bytes.
    let error = digest::populate(&mut packages, None, &|_| Ok(b"tampered".to_vec())).unwrap_err();

    // Assert: verification fails before recording a digest.
    assert!(format!("{error:#}").contains("integrity mismatch"), "{error:#}");
    assert_eq!(packages.packages["bad@1.0.0"].sha256, None);
}

#[test]
fn populate_malformed_existing_sha256_recomputes() {
    // Arrange: a package already carrying a malformed `sha256` and a `size_bytes`.
    let bytes = b"real-tarball";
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
    let bytes = b"shared-peer-tarball";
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
    let bytes = b"sri-payload";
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
    let bytes = b"sri-payload";
    let integrity = format!("{} {}", sri_sha256(bytes), sri_sha512(b"tampered"));

    // Act: compute and verify the digest.
    let error = digest::compute(bytes, &integrity).unwrap_err();

    // Assert: W3C SRI rejects the payload because the strongest algorithm (`sha512`) did not match.
    assert!(format!("{error:#}").contains("integrity mismatch"), "{error:#}");
}

#[test]
fn compute_sri_options_and_unpadded_base64_passes() {
    // Arrange: an SRI string with unpadded base64, a `?options` suffix, and a sibling wrong entry.
    let bytes = b"sri-options-payload";
    let unpadded = BASE64_STANDARD_NO_PAD.encode(Sha512::digest(bytes));
    let integrity = format!("{} SHA512-{unpadded}?ct=application/octet-stream", sri_sha512(b"old"));

    // Act: compute and verify the digest.
    let digest = digest::compute(bytes, &integrity).unwrap();

    // Assert: options are stripped, unpadded base64 decodes, and any strongest-group match passes.
    assert_eq!(digest.sha256, hex_sha256(bytes));
    assert_eq!(digest.size_bytes, bytes.len() as u64);
}
