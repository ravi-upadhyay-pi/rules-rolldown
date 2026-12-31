//! Checks bundles built with the defaults and with typed output options.

use std::env;
use std::fs;
use std::path::PathBuf;

/// The file or directory that the build passes as `variable`.
fn path(variable: &str) -> PathBuf {
    env::var_os(variable).unwrap().into()
}

fn read(variable: &str) -> String {
    fs::read_to_string(path(variable)).unwrap()
}

#[test]
fn bundle_production_defaults_minify_and_drop_entry_exports() {
    // Arrange: what only development, readable code, or importers of the bundle need.
    let absent = ["development checks", "unused export", "useState = "];

    // Act: read the bundle.
    let code = read("DEFAULTS");

    // Assert: all of it is gone, and the enum of another file is a constant.
    for text in absent {
        assert!(!code.contains(text), "{text}");
    }
    assert!(code.contains("34") && !code.contains("Small"));
}

#[test]
fn bundle_minify_false_only_removes_dead_code() {
    // Arrange: a branch for development, and a name that minifying shortens.
    let (dead, name) = ("development checks", "useState");

    // Act: read the bundle.
    let code = read("READABLE");

    // Assert: the branch is gone, and the rest is readable.
    assert!(!code.contains(dead));
    assert!(code.contains(name) && code.lines().count() > 40);
}

#[test]
fn bundle_sourcemap_file_is_linked() {
    // Arrange: the end of code with a map.
    let link = "//# sourceMappingURL=readable.mjs.map";

    // Act: read the code and its map.
    let [code, map] = ["READABLE", "READABLE_MAP"].map(read);

    // Assert: the code names the map, which names the source.
    assert!(code.trim_end().ends_with(link));
    assert!(map.contains("\"rules_rolldown/tests/output/main.ts\""), "{map}");
}

#[test]
fn bundle_for_node_keeps_entry_exports() {
    // Arrange: how Node finds an export of minified CommonJS.
    let export = "exports.unused=";

    // Act: read the bundle.
    let code = read("NODE");

    // Assert: it is there.
    assert!(code.contains(export), "{code}");
}

#[test]
fn bundle_typed_options_shape_output() {
    // Arrange: files with known names, and the start of the chunk's name.
    let expected = ["app.js", "app.js.map"];

    // Act: list the scripts.
    let entries = fs::read_dir(path("SPLIT").join("js")).unwrap();
    let mut names: Vec<_> =
        entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();

    // Assert: the package has a chunk, and the page loads the entry without its map.
    assert_eq!(names[..2], expected);
    assert_eq!(names.len(), 4);
    assert!(names[2..].iter().all(|name| name.starts_with("vendor-")), "{names:?}");
    assert!(read("PAGE").contains("src=\"/js/app.js\""));
}

#[test]
fn bundle_chunk_group_matches_cell_relative_files() {
    // Arrange: a bundle splitting a cell-owned file matched without the cell prefix.
    let expected = "helper-";

    // Act: list the generated files.
    let mut names: Vec<_> = fs::read_dir(path("SPLIT_FILES"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();

    // Assert: the matched file was placed in its named chunk.
    assert!(names.iter().any(|name| name.starts_with(expected)), "{names:?}");
}
