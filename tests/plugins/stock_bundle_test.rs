//! Checks the bundle that `:stock_bundle` builds with the built-in plugins.

use std::env;
use std::fs;
use std::path::Path;

fn read(name: &str) -> String {
    fs::read_to_string(Path::new(&env::var("BUNDLE").unwrap()).join(name)).unwrap()
}

#[test]
fn html_entries_loads_only_those() {
    // Arrange: the script tags of both entries, relative to the page.
    let [stock, typed] = ["stock", "typed"].map(|name| format!("src=\"./{name}.mjs\""));

    // Act: read the page.
    let page = read("index.html");

    // Assert: it loads the one that is listed.
    assert!(page.contains(&stock), "{page}");
    assert!(!page.contains(&typed), "{page}");
}

#[test]
fn banner_starts_every_script() {
    // Arrange: both entries.
    let names = ["stock.mjs", "typed.mjs"];

    // Act: read them.
    let scripts = names.map(read);

    // Assert: each starts with the text.
    for script in scripts {
        assert!(script.starts_with("// stock\n"), "{script}");
    }
}
