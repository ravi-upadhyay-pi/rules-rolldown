//! Checks the files that `//examples/basic_app:app` builds.

use std::env;
use std::fs;
use std::path::PathBuf;

#[test]
fn bundle_production_app_writes_every_output() {
    // Arrange: the outputs whose names do not depend on their content.
    let expected = ["app.css", "app.mjs", "app.mjs.map", "assets", "index.html"];

    // Act: list the bundle's directory.
    let entries = fs::read_dir(app()).unwrap();
    let mut names: Vec<_> =
        entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();

    // Assert: nothing is missing or left over.
    assert_eq!(names, expected);
}

#[test]
fn bundle_html_plugin_loads_script_and_stylesheet() {
    // Arrange: the configured title, and a tag for each output.
    let tags = [
        r#"<title>rules-rolldown example</title>"#,
        r#"<script type="module" src="/app.mjs"></script>"#,
        r#"<link rel="stylesheet" href="/app.css">"#,
    ];

    // Act: read the page.
    let page = read("index.html");

    // Assert: it has them all.
    for tag in tags {
        assert!(page.contains(tag), "no {tag} in {page}");
    }
}

#[test]
fn bundle_css_url_names_copied_asset() {
    // Arrange: the stylesheet's only `url(...)`.
    let styles = read("app.css");
    let (_, rest) = styles.split_once("url(").unwrap();
    let image = rest.split_once(')').unwrap().0.trim_matches(['"', '\'']);

    // Act: read the file it names.
    let content = read(image);

    // Assert: it is the library's icon.
    assert!(content.contains("<svg"), "{image}: {content}");
}

#[test]
fn bundle_messages_plugin_translates_labels() {
    // Arrange: the plugin's translation of the button's label.
    let translation = "PRESSED";

    // Act: read the script.
    let script = read("app.mjs");

    // Assert: the translation was linked in.
    assert!(script.contains(translation));
}

#[test]
fn bundle_banner_plugin_starts_script() {
    // Arrange: the text of the banner.
    let banner = "/* rules-rolldown example, MIT license */";

    // Act: read the script.
    let script = read("app.mjs");

    // Assert: it comes first, as banners are added after minifying.
    assert!(script.starts_with(banner));
}

#[test]
fn bundle_production_mode_omits_development_react() {
    // Arrange: a message that only development builds of React print.
    let message = "Download the React DevTools";

    // Act: read the script.
    let script = read("app.mjs");

    // Assert: the message is absent.
    assert!(!script.contains(message));
}

#[test]
fn bundle_sourcemap_names_library_sources() {
    // Arrange: the script and the source map next to it.
    let names = ["app.mjs", "app.mjs.map"];

    // Act: read both.
    let [script, map] = names.map(read);

    // Assert: the script links to the map, which knows the original files.
    assert!(script.trim_end().ends_with("//# sourceMappingURL=app.mjs.map"));
    assert!(map.contains("ui/button.tsx"), "{map}");
}

fn app() -> PathBuf {
    env::var_os("APP").unwrap().into()
}

fn read(name: &str) -> String {
    fs::read_to_string(app().join(name)).unwrap()
}
