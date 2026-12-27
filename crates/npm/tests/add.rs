//! `rolldown-npm add` resolves like npm, from a registry saved on disk.

use rolldown_npm::add::add;
use rolldown_npm::packages::Packages;
use rolldown_npm::registry::Registry;
use rolldown_npm::store;
use serde_json::{Value, json};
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
