//! Checks the pages that `:absolute` and `:script` build.

use std::env;
use std::fs;
use std::path::Path;

/// The page at `path` in a bundle that the build passes as `bundle`.
fn page(bundle: &str, path: &str) -> String {
    fs::read_to_string(Path::new(&env::var(bundle).unwrap()).join(path)).unwrap()
}

fn count(page: &str, tag: &str) -> usize {
    page.matches(tag).count()
}

#[test]
fn html_page_loads_only_its_entries() {
    // Arrange: the scripts of both entries.
    let [app, admin] = ["app", "pages/admin"].map(|name| format!("src=\"/absolute/js/{name}.js\""));

    // Act: read both pages.
    let [index, other] = ["index.html", "admin/index.html"].map(|path| page("ABSOLUTE", path));

    // Assert: each has its own title, which one has from a template, and its own script.
    assert!(index.contains("<title>Shop</title>") && other.contains("<title>Admin</title>"));
    assert!(index.contains(&app) && !index.contains(&admin), "{index}");
    assert!(other.contains(&admin) && !other.contains(&app), "{other}");
}

#[test]
fn html_page_links_shared_files_directly() {
    // Arrange: the kinds of files that an entry shares.
    let [styles, preload] = ["rel=\"stylesheet\"", "rel=\"modulepreload\""];

    // Act: read the page.
    let index = page("ABSOLUTE", "index.html");

    // Assert: the shared style and the own one are linked, and the shared chunk is preloaded, but
    // not what is only loaded later.
    assert_eq!((count(&index, styles), count(&index, preload)), (2, 1), "{index}");
}

#[test]
fn html_page_for_iife_has_deferred_script() {
    // Arrange: a script that is not a module.
    let script = "<script defer src=\"./index.js\"></script>";

    // Act: read the page.
    let index = page("SCRIPT", "index.html");

    // Assert: it runs like one, after the page is parsed.
    assert!(index.contains(script), "{index}");
    assert!(!index.contains("module"), "{index}");
}

#[test]
fn stable_stylesheets_exist_for_every_entry() {
    // Arrange: an entry with styles of a package, and one without any.
    let variables = ["THEMED_STYLESHEET", "PLAIN_STYLESHEET"];

    // Act: read the targets of their stylesheets.
    let [themed, plain] =
        variables.map(|name| fs::read_to_string(env::var(name).unwrap()).unwrap());

    // Assert: both are there, and only the first has rules.
    assert!(themed.contains(".theme"), "{themed}");
    assert_eq!(plain, "");
}
