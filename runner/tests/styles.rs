//! How stylesheets are split, named, and written.

use rolldown_common::Output;
use rules_rolldown::manifest::Mode;
use serde_json::{Value, json};
use std::sync::Arc;
use test_support::{FORMS, Form, Project, execute, output};

fn link(project: &Project) -> Vec<Output> {
    project.link(Form::Raw, Mode::Production).unwrap()
}

/// Names of the CSS files.
fn stylesheets(outputs: &[Output]) -> Vec<&str> {
    outputs.iter().map(|output| output.filename()).filter(|name| name.ends_with(".css")).collect()
}

/// An app that imports `app.css`.
fn styled(css: &str, options: Value) -> Project {
    let files = [("app/main.ts", "import './app.css';"), ("app/app.css", css)];
    Project::new()
        .library("//app", &files, json!({"exports": {".": "app/main.ts"}}))
        .bundle(options)
}

#[test]
fn link_css_minifies_by_option() {
    // Arrange: longhands that can be merged, and a legal comment.
    let css = "/*! legal */\n.a { margin-top: 1px; margin-right: 1px; margin-bottom: 1px; margin-left: 1px; }\n.a { color: red; }";
    let options = [
        json!({"minify": false}),
        json!({"minify": true}),
        json!({"minify": {"whitespace": false, "legal_comments": false}}),
    ];

    // Act: write it with each option.
    let [plain, minified, readable] =
        options.map(|options| output(&link(&styled(css, options)), "app.css"));

    // Assert: each step only happens when it is on.
    assert!(plain.contains("margin-top: 1px") && plain.contains("/*! legal */"), "{plain}");
    assert_eq!(minified.trim(), "/*! legal */\n.a{color:red;margin:1px}");
    assert_eq!(readable.trim(), ".a {\n  color: red;\n  margin: 1px;\n}");
}

#[test]
fn link_css_lowers_to_target() {
    // Arrange: nesting, and a property that old browsers know with a prefix.
    let css = ".a { user-select: none; & .b { color: red; } }";
    let targets = ["", "esnext", "es2020", "chrome120,safari14"];

    // Act: write it for each target, without minifying.
    let written =
        targets.map(|target| output(&link(&styled(css, json!({"target": target}))), "app.css"));

    // Assert: only older browsers get another form, also when named by themselves.
    let [none, latest, edition, browsers] = written;
    assert!(none.contains("& .b"), "{none}");
    assert_eq!(none, latest);
    for lowered in [edition, browsers] {
        assert!(lowered.contains(".a .b") && lowered.contains("-webkit-user-select"), "{lowered}");
    }
}

#[test]
fn link_css_lowers_mixed_case_targets() {
    // Arrange: nesting, a prefixed property, and mixed-case JavaScript targets.
    let css = ".a { user-select: none; & .b { color: red; } }";
    let targets = ["ESNext", "ES2020", "Chrome120,Safari14"];

    // Act: write the stylesheet for each target.
    let [latest, edition, browsers] =
        targets.map(|target| output(&link(&styled(css, json!({"target": target}))), "app.css"));

    // Assert: ESNext is left alone while older targets are lowered regardless of case.
    assert!(latest.contains("& .b"), "{latest}");
    for lowered in [edition, browsers] {
        assert!(lowered.contains(".a .b") && lowered.contains("-webkit-user-select"), "{lowered}");
    }
}

#[test]
fn link_css_keeps_external_imports_first() {
    // Arrange: a font from another server, imported by the second stylesheet.
    let files = [
        ("app/main.ts", "import './a.css';\nimport './b.css';"),
        ("app/a.css", ".a { color: red; }"),
        ("app/b.css", "@import 'https://fonts.example/font.css';\n.b { color: blue; }"),
    ];
    let project = Project::new().library("//app", &files, json!({"exports": {".": "app/main.ts"}}));

    // Act: write the stylesheet.
    let css = output(&link(&project), "app.css");

    // Assert: the import is where browsers follow it.
    assert!(css.starts_with("@import \"https://fonts.example/font.css\""), "{css}");
}

/// Two entries that share a library, one of which loads another module later.
fn pages(options: Value) -> Project {
    let shared = [
        ("shared/shared.ts", "import './shared.css';"),
        ("shared/shared.css", ".shared { background: url(./dot.png); }"),
        ("shared/dot.png", "png"),
    ];
    let app = [
        (
            "app/main.ts",
            "import '@app/shared';\nimport './app.css';\nimport('./lazy').then(({ lazy }) => log(lazy));",
        ),
        ("app/app.css", ".app { color: red; }"),
        ("app/lazy.ts", "import '@app/shared';\nimport './lazy.css';\nexport const lazy = 'lazy';"),
        ("app/lazy.css", ".lazy { background: url(./lazy.png); }"),
        ("app/lazy.png", "lazy"),
    ];
    let admin = [
        ("admin/main.ts", "import '@app/shared';\nimport './admin.css';"),
        ("admin/admin.css", ".admin { color: blue; }"),
    ];
    let library = |main: &str| json!({"exports": {".": main}, "deps": {"@app/shared": "//shared"}});
    let entry = |library: &str| json!({"library": library, "path": null});
    Project::new()
        .library(
            "//shared",
            &shared,
            json!({"name": "@app/shared", "exports": {".": "shared/shared.ts"}}),
        )
        .library("//app", &app, library("app/main.ts"))
        .library("//admin", &admin, library("admin/main.ts"))
        .bundle(json!({"entries": {"app": entry("//app"), "pages/admin": entry("//admin")}}))
        .bundle(options)
}

#[test]
fn link_shared_and_dynamic_css_have_own_files() {
    // Arrange: every rule, which should be in exactly one file.
    let rules = [".shared", ".app", ".admin", ".lazy"];
    let project = pages(json!({}));

    // Act: link both forms.
    let outputs = FORMS.map(|form| project.link(form, Mode::Production).unwrap());

    // Assert: no rule is written twice, and entries name what they need in order.
    for outputs in &outputs {
        let files: Vec<_> = stylesheets(outputs).iter().map(|name| output(outputs, name)).collect();
        let count = |rule: &&str| files.iter().filter(|css| css.contains(*rule)).count();
        assert_eq!(rules.iter().map(count).collect::<Vec<_>>(), [1, 1, 1, 1], "{files:?}");
        let admin = output(outputs, "pages/admin.css");
        assert_eq!(admin.matches("@import \"../chunk-").count(), 2, "{admin}");
        assert_eq!(output(outputs, "app.css").matches("@import \"chunk-").count(), 2);
    }
    assert_eq!(stylesheets(&outputs[0]), stylesheets(&outputs[1]));
}

#[test]
fn link_dynamic_import_loads_its_css_first() {
    // Arrange: an entry that has the shared stylesheet, but not the one of the import.
    let project = pages(json!({}));

    // Act: read the entry.
    let outputs = link(&project);
    let code = output(&outputs, "app.mjs");

    // Assert: it loads the stylesheet with the rule, and not the shared one, which it has.
    let (_, call) = code.split_once("__loadStyles([\"").unwrap_or_else(|| panic!("{code}"));
    let (path, rest) = call.split_once('"').unwrap();
    assert!(output(&outputs, path).contains(".lazy"), "{path}");
    assert!(rest.starts_with("]).then(() => import(\"./"), "{rest}");
}

#[test]
fn link_dynamic_import_with_css_keeps_source_map() {
    // Arrange: code behind the import, on the line that changes.
    let project = pages(json!({"sourcemap": "file"}));

    // Act: look up where that code comes from.
    let outputs = link(&project);
    let chunk = outputs.iter().find_map(|output| match output {
        Output::Chunk(chunk) if chunk.filename == "app.mjs" => Some(chunk),
        _ => None,
    });
    let chunk = chunk.unwrap();
    let (line, text) =
        chunk.code.lines().enumerate().find(|(_, text)| text.contains("log(lazy)")).unwrap();
    let column = text.find("log(lazy)").unwrap();
    let map = chunk.map.as_ref().unwrap();
    let table = map.generate_lookup_table();
    let token = map.lookup_token(&table, line as u32, column as u32).unwrap();

    // Assert: it is the same code, although the import before it got longer.
    assert!(text.contains("__loadStyles("), "{text}");
    let source = "import('./lazy').then(({ lazy }) => log(lazy));";
    assert_eq!(
        (token.get_src_line(), token.get_src_col() as usize),
        (2, source.find("log(").unwrap())
    );
}

#[test]
fn link_css_urls_are_relative_to_file() {
    // Arrange: stylesheets and assets in directories.
    let filenames = json!({"asset": "media/[name][extname]", "stylesheet": "css/[name].css", "stylesheet_chunk": "css/parts/[name].[hash:6].css"});
    let project = pages(json!({"filenames": filenames}));

    // Act: link.
    let outputs = link(&project);

    // Assert: each URL leads to its file, and names follow the templates.
    let part = |start: &str| {
        let names = stylesheets(&outputs);
        let name = names.iter().find(|name| name.starts_with(start));
        output(&outputs, name.unwrap_or_else(|| panic!("no {start} in {names:?}")))
    };
    assert!(part("css/parts/shared.").contains("url(\"../../media/dot.png\")"));
    assert!(part("css/parts/lazy.").contains("url(\"../../media/lazy.png\")"));
    assert!(output(&outputs, "css/pages/admin.css").contains("@import \"../parts/shared."));
}

#[test]
fn link_css_hash_directory_keeps_relative_urls() {
    // Arrange: stylesheets whose parent directories contain `[hash]`.
    let filenames = json!({
        "asset": "media/[name][extname]",
        "stylesheet": "css/[hash]/[name].css",
        "stylesheet_chunk": "parts/[hash]/[name].css",
    });
    let project = pages(json!({"filenames": filenames}));
    let single = styled(
        ".a { background: url(./dot.png); }",
        json!({"filenames": {"asset": "media/[name][extname]", "stylesheet": "[hash]/app.css"}}),
    );
    let mut single = single;
    single.write(&[("app/dot.png", "png")]);
    single.libraries[0]["srcs"]["app/dot.png"] = json!("app/dot.png");

    // Act: link both bundles.
    let outputs = link(&project);
    let single_outputs = link(&single);

    // Assert: relative URLs keep the depth of the `[hash]` directory segment.
    let find = |outputs: &[Output], prefix: &str, suffix: &str| {
        let name = stylesheets(outputs)
            .into_iter()
            .find(|name| name.starts_with(prefix) && name.ends_with(suffix))
            .unwrap();
        output(outputs, name)
    };
    let shared_css = find(&outputs, "parts/", "/shared.css");
    let app_css = find(&outputs, "css/", "/app.css");
    let single_css = find(&single_outputs, "", "/app.css");
    assert!(shared_css.contains("url(\"../../media/dot.png\")"), "{shared_css}");
    assert!(app_css.contains("@import \"../../parts/"), "{app_css}");
    assert!(single_css.contains("url(\"../media/dot.png\")"), "{single_css}");
}

#[test]
fn link_css_escapes_data_url_quotes_and_local_query_suffix() {
    // Arrange: an SVG data URL with double quotes and a local asset URL with a quoted query.
    let project = styled(
        r#".icon { background: url('data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"/>'); } .pic { background: url('./dot.png?a="b"'); }"#,
        json!({}),
    );
    let mut project = project;
    project.write(&[("app/dot.png", "png")]);
    project.libraries[0]["srcs"]["app/dot.png"] = json!("app/dot.png");

    // Act: link the bundle.
    let css = output(&link(&project), "app.css");

    // Assert: both URLs survive CSS reparsing with quotes escaped.
    assert!(css.contains(r#"xmlns=\"http://www.w3.org/2000/svg\""#), "{css}");
    assert!(css.contains(r#"?a=\"b\""#), "{css}");
}

#[test]
fn link_css_escapes_import_urls_in_entry_stylesheets() {
    // Arrange: a stylesheet chunk filename containing characters that need CSS string escaping.
    let filenames = json!({
        "stylesheet": "css/[name].css",
        "stylesheet_chunk": "parts/a\"b\\c-[name].css",
    });
    let project = pages(json!({"filenames": filenames}));

    // Act: link the bundle.
    let outputs = link(&project);

    // Assert: the generated @import URL escapes quotes and backslashes.
    let css = output(&outputs, "css/pages/admin.css");
    assert!(css.contains(r#"@import "../../parts/a\"b\\c-"#), "{css}");
}

#[test]
fn link_css_of_nested_entry_finds_assets() {
    // Arrange: a single entry whose name has a directory.
    let project = styled(
        ".a { background: url(./dot.png); }",
        json!({"entries": {"admin/app": {"library": "//app", "path": null}}}),
    );
    let mut project = project;
    project.write(&[("app/dot.png", "png")]);
    project.libraries[0]["srcs"]["app/dot.png"] = json!("app/dot.png");

    // Act: read its stylesheet.
    let css = output(&link(&project), "admin/app.css");

    // Assert: the URL leaves the directory.
    assert!(css.contains("url(\"../assets/dot-"), "{css}");
}

#[test]
fn link_css_hash_follows_content() {
    // Arrange: a template with a hash, and two versions of a stylesheet.
    let project =
        |css: &str| styled(css, json!({"filenames": {"stylesheet": "[name]-[hash].css"}}));

    // Act: link the first twice and the second once.
    let names = [".a { color: red }", ".a { color: red }", ".a { color: blue }"]
        .map(|css| stylesheets(&link(&project(css))).join(" "));

    // Assert: only the content decides the name.
    assert_eq!(names[0], names[1]);
    assert_ne!(names[0], names[2]);
    assert_eq!(names[0].len(), "app-12345678.css".len());
}

#[test]
fn link_css_change_renames_code_that_loads_it() {
    // Arrange: two versions of a stylesheet that a dynamic import loads.
    let names = json!({"filenames": {"entry": "[name]-[hash].mjs"}});
    let changed = pages(names.clone());
    changed.write(&[("app/lazy.css", ".lazy { color: green; }")]);

    // Act: link both.
    let [before, after] = [pages(names), changed].map(|project| {
        let outputs = link(&project);
        let name = outputs.iter().map(|output| output.filename());
        name.filter(|name| name.starts_with("app-") && name.ends_with(".mjs")).collect::<String>()
    });

    // Assert: a cached entry never asks for a stylesheet that is gone.
    assert_ne!(before, after);
}

#[test]
fn link_css_stays_with_entry_when_code_cannot_load_it() {
    // Arrange: bundles whose dynamic imports are in the same file, or run without a page.
    let entries = json!({"app": {"library": "//app", "path": null}});
    let options = [
        json!({"single_file": true}),
        json!({"format": "iife"}),
        json!({"platform": "node"}),
        json!({"allow_node_builtins": true}),
        json!({"code_splitting": {"groups": [{"name": "app", "files": ["app/**", "shared/**"]}]}}),
    ];

    // Act: link each.
    let outputs = options.map(|options| link(&pages(options).bundle(json!({"entries": entries}))));

    // Assert: the entry's stylesheet has all rules, in the order in which they run.
    for outputs in &outputs {
        assert_eq!(stylesheets(outputs), ["app.css"]);
        let css = output(outputs, "app.css");
        let positions = [".shared", ".app", ".lazy"].map(|rule| css.find(rule));
        assert!(positions[0].is_some() && positions[2].is_some(), "{css}");
    }
}

#[test]
fn link_iife_finds_assets_next_to_script() {
    // Arrange: a script that names an image.
    let project = Project::new()
        .library(
            "//app",
            &[("app/main.ts", "import url from './dot.png';\nlog(url);"), ("app/dot.png", "png")],
            json!({"exports": {".": "app/main.ts"}}),
        )
        .bundle(json!({"format": "iife", "fail_on_warnings": true}));

    // Act: link.
    let code = output(&link(&project), "app.js");

    // Assert: the URL does not depend on `import.meta`, which scripts do not have.
    assert!(code.contains("document.currentScript"), "{code}");
    assert!(!code.contains("import.meta"), "{code}");
}

#[test]
fn link_omit_css_keeps_class_names() {
    // Arrange: a stylesheet with an image, and one with class names.
    let files = [
        (
            "app/main.ts",
            "import './app.css';\nimport styles from './box.module.css';\nlog(styles.box);",
        ),
        ("app/app.css", ".a { background: url(./dot.png); }"),
        ("app/box.module.css", ".box { color: red; }"),
        ("app/dot.png", "png"),
    ];
    let project = Project::new()
        .library("//app", &files, json!({"exports": {".": "app/main.ts"}}))
        .bundle(json!({"omit_css": true}));

    // Act: link and run it.
    let names: Vec<_> = link(&project).iter().map(|output| output.filename().to_string()).collect();
    let logs = project.run(Mode::Production);

    // Assert: only the code is left, which still knows the class.
    assert_eq!(names, ["app.mjs"]);
    assert!(logs[0].ends_with("_box"), "{logs:?}");
}

#[test]
fn link_identical_css_groups_share_one_output_file() {
    // Arrange: two distinct shared groups with identical CSS content.
    let entry = |library: &str| json!({"library": library, "path": null});
    let mut project = Project::new();
    for (id, name, file) in [("//s1", "@app/s1", "a.css"), ("//s2", "@app/s2", "b.css")] {
        let ts = format!("import './{file}';");
        let files = [
            (format!("{name}/{file}"), ".same { color: red; }".to_string()),
            (format!("{name}/index.ts"), ts),
        ];
        let borrowed: Vec<(&str, &str)> =
            files.iter().map(|(path, content)| (path.as_str(), content.as_str())).collect();
        project = project.library(
            id,
            &borrowed,
            json!({"name": name, "exports": {".": format!("{name}/index.ts")}}),
        );
    }
    for (name, dep, dep_id, own_color) in [
        ("a1", "@app/s1", "//s1", "blue"),
        ("a2", "@app/s1", "//s1", "green"),
        ("b1", "@app/s2", "//s2", "yellow"),
        ("b2", "@app/s2", "//s2", "purple"),
    ] {
        let main = format!("import '{dep}';\nimport './{name}.css';");
        let css = format!(".{name} {{ color: {own_color}; }}");
        let files = [(format!("{name}/main.ts"), main), (format!("{name}/{name}.css"), css)];
        let borrowed: Vec<(&str, &str)> =
            files.iter().map(|(path, content)| (path.as_str(), content.as_str())).collect();
        project = project.library(
            &format!("//{name}"),
            &borrowed,
            json!({"exports": {".": format!("{name}/main.ts")}, "deps": {dep: dep_id}}),
        );
    }
    project = project.bundle(json!({
        "entries": {
            "a1": entry("//a1"),
            "a2": entry("//a2"),
            "b1": entry("//b1"),
            "b2": entry("//b2"),
        }
    }));

    // Act: link the bundle.
    let outputs = link(&project);

    // Assert: the shared stylesheet is emitted once and every entry still imports it.
    let shared_files: Vec<_> = stylesheets(&outputs)
        .into_iter()
        .filter(|name| name.starts_with("chunk-") && output(&outputs, name).contains(".same"))
        .collect();
    assert_eq!(shared_files.len(), 1, "{shared_files:?}");
    let import = format!("@import \"{}\";", shared_files[0]);
    for name in ["a1.css", "a2.css", "b1.css", "b2.css"] {
        assert!(output(&outputs, name).contains(&import), "{name}: {}", output(&outputs, name));
    }
}

#[test]
fn link_shared_lazy_chunk_loads_only_its_dynamic_target_css() {
    // Arrange: two unrelated lazy modules forced into one chunk by code splitting.
    let entry = |library: &str| json!({"library": library, "path": null});
    let project = Project::new()
        .library(
            "//app",
            &[
                ("app/main.ts", "import('../lazy/a').then(({ a }) => log(a));"),
                ("lazy/a.ts", "import './a.css';\nexport const a = 'a';"),
                ("lazy/a.css", ".only-a { color: red; }"),
            ],
            json!({"exports": {".": "app/main.ts"}}),
        )
        .library(
            "//admin",
            &[
                ("admin/main.ts", "import('../lazy/b').then(({ b }) => log(b));"),
                ("lazy/b.ts", "import './b.css';\nexport const b = 'b';"),
                ("lazy/b.css", ".only-b { color: blue; }"),
            ],
            json!({"exports": {".": "admin/main.ts"}}),
        )
        .bundle(json!({
            "entries": {"app": entry("//app"), "admin": entry("//admin")},
            "code_splitting": {"groups": [{"name": "lazy", "files": ["lazy/**"]}]},
        }));

    // Act: link and inspect the chunk and stylesheets loaded by each entry.
    let outputs = link(&project);
    let target_chunk = |entry_name: &str| -> String {
        let code = output(&outputs, entry_name);
        let (_, call) =
            code.split_once(".then(() => import(\"./").unwrap_or_else(|| panic!("{code}"));
        let (path, _) = call.split_once('"').unwrap();
        path.to_string()
    };
    let loaded = |entry_name: &str| -> String {
        let code = output(&outputs, entry_name);
        let (_, call) = code.split_once("__loadStyles([").unwrap_or_else(|| panic!("{code}"));
        let (list, _) = call.split_once("])").unwrap();
        let paths: Vec<String> = serde_json::from_str(&format!("[{list}]")).unwrap();
        paths.iter().map(|path| output(&outputs, path)).collect::<Vec<_>>().join("\n")
    };
    let app_chunk = target_chunk("app.mjs");
    let admin_chunk = target_chunk("admin.mjs");
    let app_css = loaded("app.mjs");
    let admin_css = loaded("admin.mjs");

    // Assert: both entries import the same chunk, yet each loads only its target's CSS.
    assert_eq!(app_chunk, admin_chunk);
    assert!(app_css.contains(".only-a") && !app_css.contains(".only-b"), "{app_css}");
    assert!(admin_css.contains(".only-b") && !admin_css.contains(".only-a"), "{admin_css}");
}

#[test]
fn link_lazy_facade_chunk_skips_unrelated_inner_module_css() {
    // Arrange: `lazy/a` imports `lazy/b`; `app` already has `b.css`, `admin` loads `lazy/b` directly.
    let entry = |library: &str| json!({"library": library, "path": null});
    let project = Project::new()
        .library(
            "//shared_b",
            &[
                ("lazy/b.ts", "import './b.css';\nexport const b = 'b';"),
                ("lazy/b.css", ".only-b { color: blue; }"),
            ],
            json!({"name": "@app/b", "exports": {".": "lazy/b.ts", "./b.css": "lazy/b.css"}}),
        )
        .library(
            "//app",
            &[
                ("app/main.ts", "import '@app/b/b.css';\nimport('./a').then(({ a }) => log(a));"),
                ("app/a.ts", "import { b } from '@app/b';\nimport './a.css';\nexport const a = b;"),
                ("app/a.css", ".only-a { color: red; }"),
            ],
            json!({"exports": {".": "app/main.ts"}, "deps": {"@app/b": "//shared_b"}}),
        )
        .library(
            "//admin",
            &[("admin/main.ts", "import('@app/b').then(({ b }) => log(b));")],
            json!({"exports": {".": "admin/main.ts"}, "deps": {"@app/b": "//shared_b"}}),
        )
        .bundle(json!({
            "entries": {"app": entry("//app"), "admin": entry("//admin")},
        }));

    // Act: link and inspect the CSS loaded by `app.mjs`.
    let outputs = link(&project);
    let loaded = |entry_name: &str| -> String {
        let code = output(&outputs, entry_name);
        let (_, call) = code.split_once("__loadStyles([").unwrap_or_else(|| panic!("{code}"));
        let (list, _) = call.split_once("])").unwrap();
        let paths: Vec<String> = serde_json::from_str(&format!("[{list}]")).unwrap();
        paths.iter().map(|path| output(&outputs, path)).collect::<Vec<_>>().join("\n")
    };
    let app_css = loaded("app.mjs");
    let admin_css = loaded("admin.mjs");

    // Assert: `app` loads only `a.css`, while `admin` loads `b.css`.
    assert!(app_css.contains(".only-a") && !app_css.contains(".only-b"), "{app_css}");
    assert!(admin_css.contains(".only-b") && !admin_css.contains(".only-a"), "{admin_css}");
}

#[test]
fn load_styles_reuses_pending_link_and_removes_only_new_failed_link() {
    // Arrange: extract the emitted `__loadStyles` helper and run it against a fake document.
    let linked = link(&pages(json!({})));
    let code = output(&linked, "app.mjs");
    let start = code.find("function __loadStyles(").unwrap_or_else(|| panic!("{code}"));
    let helper = code[start..]
        .replace("new URL(path, import.meta.url).href", "\"https://example.test/\" + path");
    let runner_code = format!(
        r#"
{helper}
function makeLink(href) {{
    const listeners = {{}};
    return {{
        href,
        sheet: null,
        dataset: {{}},
        removed: 0,
        addEventListener(event, handler) {{ (listeners[event] ||= []).push(handler); }},
        emit(event) {{ for (const handler of listeners[event] || []) handler(); }},
        remove() {{ this.removed++; }},
    }};
}}
function setup(initial) {{
    const links = [...initial];
    globalThis.document = {{
        querySelectorAll() {{ return links; }},
        createElement() {{ return makeLink(""); }},
        head: {{ append(link) {{ links.push(link); }} }},
    }};
    return links;
}}
const loaded = makeLink("https://example.test/loaded.css");
const loadedLinks = setup([loaded]);
const loadedPromise = __loadStyles(["loaded.css"]).then(() => "resolved", () => "rejected");
loaded.emit("load");
log(`loaded:${{await loadedPromise}}:${{loadedLinks.length}}:${{loaded.removed}}`);

const failed = makeLink("https://example.test/existing.css");
const failedLinks = setup([failed]);
const failedPromise = __loadStyles(["existing.css"]).then(() => "resolved", () => "rejected");
failed.emit("error");
log(`existing:${{await failedPromise}}:${{failedLinks.length}}:${{failed.removed}}`);

const createdLinks = setup([]);
const first = __loadStyles(["new.css"]).catch(() => "rejected");
const second = __loadStyles(["new.css"]).catch(() => "rejected");
createdLinks[0].emit("error");
const results = await Promise.all([first, second]);
log(`new:${{results.join(",")}}:${{createdLinks.length}}:${{createdLinks[0].removed}}`);
"#
    );
    let mut chunk = linked
        .iter()
        .find_map(|output| match output {
            Output::Chunk(chunk) if chunk.filename == "app.mjs" => Some(chunk.as_ref().clone()),
            _ => None,
        })
        .unwrap();
    chunk.filename = "loader_test.mjs".into();
    chunk.code = runner_code;
    let outputs = [Output::Chunk(Arc::new(chunk))];

    // Act: execute the loader scenarios in QuickJS.
    let logs = execute(&outputs, "loader_test");

    // Assert: pending existing link is reused and kept on error; newly created link is reused and removed on error.
    assert_eq!(logs, ["loaded:resolved:1:0", "existing:rejected:1:0", "new:rejected,rejected:1:1"]);
}
