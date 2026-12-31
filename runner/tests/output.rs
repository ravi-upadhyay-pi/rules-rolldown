//! Options for minifying, splitting, naming, and mapping output.

use rolldown_common::Output;
use rules_rolldown::manifest::Mode;
use serde_json::{Value, json};
use std::path::Path;
use test_support::{FORMS, Form, Project, execute, output};

/// An app with one file, in a bundle with `options`.
fn app(code: &str, options: Value) -> Project {
    Project::new().library("//app", &[("app/main.ts", code)], json!({})).bundle(options)
}

fn link(project: &Project) -> Vec<Output> {
    project.link(Form::Raw, Mode::Production).unwrap()
}

fn script(project: &Project) -> String {
    output(&link(project), "app.mjs")
}

fn names(outputs: &[Output]) -> Vec<&str> {
    outputs.iter().map(|output| output.filename()).collect()
}

#[test]
fn link_production_without_minify_removes_dead_code() {
    // Arrange: a branch that only runs in development.
    let code = "if (process.env.NODE_ENV !== 'production') { log('checks'); }\nlog('main');";
    let project = app(code, json!({}));

    // Act: link both modes.
    let [development, production] =
        Mode::ALL.map(|mode| output(&project.link(Form::Raw, mode).unwrap(), "app.mjs"));

    // Assert: production drops the branch but keeps whitespace, and development has all code.
    assert!(development.contains("checks"), "{development}");
    assert!(!production.contains("checks"), "{production}");
    assert!(production.contains("log(\"main\");\n"), "{production}");
}

#[test]
fn link_minify_options_drop_what_they_name() {
    // Arrange: code for each option.
    let code = "console.log('noise');\nDEV: log('label');\nconst unused = pure('call');\n/*! legal */\nlog('main');\ndeclare function pure(text: string): string;";
    let options = json!({"legal_comments": false, "drop_console": true, "drop_labels": ["DEV"], "pure_functions": ["pure"]});

    // Act: minify with and without them.
    let [plain, dropped] =
        [json!(true), options].map(|minify| script(&app(code, json!({"minify": minify}))));

    // Assert: only the options remove the code.
    for text in ["noise", "label", "call", "legal"] {
        assert!(plain.contains(text), "{text}: {plain}");
        assert!(!dropped.contains(text), "{text}: {dropped}");
    }
    assert!(dropped.contains("main"), "{dropped}");
}

#[test]
fn link_minify_options_turn_off_steps() {
    // Arrange: a local name, and options that only remove whitespace.
    let code =
        "const greeting = read();\nlog(greeting + greeting);\ndeclare function read(): string;";
    let options = json!({"minify": {"mangle": false, "compress": false}});

    // Act: link.
    let script = script(&app(code, options));

    // Assert: the name stays, and the code is on one line.
    assert!(script.starts_with("const greeting=read();log(greeting+greeting);"), "{script}");
}

#[test]
fn link_minify_compress_false_drops_labels() {
    // Arrange: a labeled statement minified with compress disabled and drop_labels enabled.
    let code = "DEV: log('label');\nlog('main');";
    let options = json!({"minify": {"compress": false, "drop_labels": ["DEV"]}});

    // Act: link.
    let script = script(&app(code, options));

    // Assert: the labeled statement is still dropped without compression.
    assert!(!script.contains("label"), "{script}");
    assert!(script.contains("main"), "{script}");
}

#[test]
fn link_keep_names_survives_minifying() {
    // Arrange: a function that logs its own name.
    let code = "function describe() { return describe.name; }\nlog(describe());\nlog(describe());";
    let project = |keep_names: bool| app(code, json!({"minify": true, "keep_names": keep_names}));

    // Act: run it with and without the option.
    let kept = project(true).run(Mode::Production);
    let shortened = project(false).run(Mode::Production);

    // Assert: only the option keeps the name.
    assert_eq!(kept, ["describe", "describe"]);
    assert_ne!(shortened, kept);
}

#[test]
fn link_minified_cjs_keeps_exports_readable() {
    // Arrange: a CommonJS bundle with an export.
    let project =
        app("export const answer = Number('42');", json!({"format": "cjs", "minify": true}));

    // Act: link.
    let code = output(&link(&project), "app.cjs");

    // Assert: Node's scanner can find it.
    assert!(code.contains("exports.answer="), "{code}");
}

#[test]
fn link_drop_entry_exports_removes_unused_ones() {
    // Arrange: an entry with an export that nothing imports.
    let code = "export const unused = 'unused export';\nlog('main');";

    // Act: link with and without the option.
    let [kept, dropped] =
        [false, true].map(|drop| script(&app(code, json!({"drop_entry_exports": drop}))));

    // Assert: only the option removes it.
    assert!(kept.contains("unused export"), "{kept}");
    assert!(!dropped.contains("unused"), "{dropped}");
}

/// Two entries that share a library and a package.
fn pages(options: Value) -> Project {
    let library = |name: &str| {
        (
            format!("//{name}"),
            format!("{name}/main.ts"),
            format!(
                "import {{ shared }} from '@app/shared';\nimport {{ react }} from 'react';\nlog('{name} ' + shared + react);"
            ),
        )
    };
    let deps = json!({"deps": {"@app/shared": "//shared", "react": "react@19.0.0"}});
    let package = [
        ("package.json", r#"{"name": "react", "type": "module"}"#),
        ("index.js", "export const react = String('react');"),
    ];
    let mut project = Project::new()
        .library(
            "//shared",
            &[("shared/shared.ts", "export const shared = String('shared ');")],
            json!({"name": "@app/shared"}),
        )
        .package("react@19.0.0", &package, json!({}));
    for (id, path, code) in [library("app"), library("admin")] {
        project = project.library(&id, &[(path.as_str(), code.as_str())], deps.clone());
    }
    let entry = |library: &str| json!({"library": library, "path": null});
    project
        .bundle(json!({"entries": {"app": entry("//app"), "admin": entry("//admin")}}))
        .bundle(options)
}

#[test]
fn link_chunk_groups_follow_packages_and_files() {
    // Arrange: a group for a package, and one for a library's files.
    let groups = json!([
        {"name": "vendor", "packages": ["rea*"]},
        {"name": "common", "files": ["shared/**"]},
    ]);
    let project = pages(json!({"code_splitting": {"groups": groups}}));

    // Act: link both forms.
    let outputs = FORMS.map(|form| project.link(form, Mode::Production).unwrap());

    // Assert: each has its own code, and the entries run.
    for outputs in &outputs {
        let chunk = |start: &str| {
            let name = names(outputs).into_iter().find(|name| name.starts_with(start));
            output(outputs, name.unwrap_or_else(|| panic!("no {start} in {:?}", names(outputs))))
        };
        assert!(chunk("vendor-").contains("\"react\""));
        assert!(chunk("common-").contains("\"shared \""));
        assert_eq!(execute(outputs, "admin"), ["admin shared react"]);
    }
}

#[test]
fn link_chunk_group_size_limit_keeps_small_group_out() {
    // Arrange: a group that is smaller than its limit.
    let group = json!({"name": "vendor", "packages": ["react"], "min_size": 100000});
    let project = pages(json!({"code_splitting": {"groups": [group]}}));

    // Act: link.
    let outputs = link(&project);

    // Assert: it was not created.
    assert!(
        !names(&outputs).iter().any(|name| name.starts_with("vendor")),
        "{:?}",
        names(&outputs)
    );
}

#[test]
fn link_filenames_name_every_kind_of_output() {
    // Arrange: templates for entries, chunks, and assets.
    let filenames = json!({"entry": "js/[name].[hash:6].js", "chunk": "js/shared/[hash].js", "asset": "media/[name][extname]"});
    let project = Project::new()
        .library(
            "//app",
            &[
                ("app/main.ts", "import url from './logo.png';\nimport('./lazy');\nlog(url);"),
                ("app/lazy.ts", "log('lazy');"),
                ("app/logo.png", "png"),
            ],
            json!({"exports": {".": "app/main.ts"}}),
        )
        .bundle(json!({"filenames": filenames}));

    // Act: link.
    let outputs = link(&project);

    // Assert: each kind follows its template.
    let names = names(&outputs);
    assert!(names.contains(&"media/logo.png"), "{names:?}");
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("js/app.") && name.len() == "js/app.123456.js".len()),
        "{names:?}"
    );
    assert!(names.iter().any(|name| name.starts_with("js/shared/")), "{names:?}");
}

#[test]
fn link_sourcemap_names_files_like_imports_do() {
    // Arrange: a library, a virtual path below it, and a package in directories of the build.
    let project = pages(json!({"sourcemap": "file"}));

    // Act: read the sources of all maps, in both forms.
    let sources = FORMS.map(|form| {
        let outputs = project.link(form, Mode::Production).unwrap();
        let maps = outputs.iter().filter(|output| output.filename().ends_with(".map"));
        let mut sources: Vec<String> = maps
            .flat_map(|map| {
                let map: Value = serde_json::from_slice(map.content_as_bytes()).unwrap();
                serde_json::from_value::<Vec<String>>(map["sources"].clone()).unwrap()
            })
            .collect();
        sources.sort();
        sources
    });

    // Assert: none shows where the build put it.
    let expected =
        ["admin/main.ts", "app/main.ts", "node_modules/react/index.js", "shared/shared.ts"];
    assert_eq!(sources, [expected, expected]);
}

#[test]
fn link_sourcemap_modes_differ_in_link() {
    // Arrange: every mode.
    let modes = ["file", "hidden", "inline"];

    // Act: link with each.
    let outputs = modes.map(|mode| link(&app("log('main');", json!({"sourcemap": mode}))));

    // Assert: the code links to a file, to none, or to the map itself.
    let [file, hidden, inline] = outputs.each_ref().map(|outputs| output(outputs, "app.mjs"));
    assert!(file.contains("sourceMappingURL=app.mjs.map"), "{file}");
    assert!(!hidden.contains("sourceMappingURL"), "{hidden}");
    assert!(inline.contains("sourceMappingURL=data:"), "{inline}");
    let has_map = outputs.map(|outputs| names(&outputs).contains(&"app.mjs.map"));
    assert_eq!(has_map, [true, true, false]);
}

#[test]
fn link_enum_of_other_library_is_inlined_in_every_form() {
    // Arrange: a constant of an enum in another library.
    let project = Project::new()
        .library(
            "//size",
            &[("size/size.ts", "export enum Size { Small = 12, Large = 34 }")],
            json!({"name": "@app/size"}),
        )
        .library(
            "//app",
            &[("app/main.ts", "import { Size } from '@app/size';\nlog(String(Size.Large));")],
            json!({"deps": {"@app/size": "//size"}}),
        );

    // Act: link both forms.
    let [raw, prebundled] =
        FORMS.map(|form| output(&project.link(form, Mode::Production).unwrap(), "app.mjs"));

    // Assert: the value is in the code, and the enum is gone.
    assert_eq!(raw, prebundled);
    assert!(raw.contains("34") && !raw.contains("12"), "{raw}");
}

#[test]
fn link_url_assets_copies_file() {
    // Arrange: a file that is only named by a URL, with and without `./`.
    let project = |url: &str, options: Value| {
        let code = format!("log(new URL('{url}', import.meta.url).pathname);");
        let files = [("app/main.ts", code.as_str()), ("app/game.wasm", "wasm")];
        Project::new()
            .library("//app", &files, json!({"exports": {".": "app/main.ts"}}))
            .bundle(options)
    };

    // Act: link with the option, and without it.
    let copied =
        ["./game.wasm", "game.wasm"].map(|url| link(&project(url, json!({"url_assets": true}))));
    let left = link(&project("./game.wasm", json!({})));

    // Assert: the option copies the file and changes the URL.
    for outputs in copied {
        let names = names(&outputs);
        let asset = names.iter().find(|name| name.starts_with("assets/game-")).unwrap();
        assert!(output(&outputs, "app.mjs").contains(asset), "{asset}");
    }
    assert_eq!(names(&left), ["app.mjs"]);
    assert!(output(&left, "app.mjs").contains("\"./game.wasm\""));
}

#[test]
fn link_url_assets_of_code_fails() {
    // Arrange: a worker, which would need a bundle of its own.
    let code = "new Worker(new URL('./worker.ts', import.meta.url));";
    let files = [("app/main.ts", code), ("app/worker.ts", "")];
    let project = Project::new()
        .library("//app", &files, json!({"exports": {".": "app/main.ts"}}))
        .bundle(json!({"url_assets": true}));

    // Act: link.
    let error = project.link_error();

    // Assert: the file is named instead of leaving a URL that leads nowhere.
    assert!(error.contains("worker.ts"), "{error}");
}

/// An app that names a static file by URL.
fn static_url(options: Value) -> Project {
    let code = "log(new URL('game.wasm', import.meta.url).pathname);";
    app(code, json!({"url_assets": true, "static_files": {"game.wasm": "game.wasm"}}))
        .bundle(options)
}

#[test]
fn link_url_of_static_file_stays() {
    // Arrange: a URL that no library has a file for, but the bundle has.
    let project = static_url(json!({}));
    project.write(&[("game.wasm", "wasm")]);

    // Act: link.
    let outputs = link(&project);

    // Assert: it is still right, as the code is next to the file.
    assert_eq!(names(&outputs), ["app.mjs"]);
    assert!(output(&outputs, "app.mjs").contains("new URL(\"game.wasm\", import.meta.url)"));
}

#[test]
fn link_url_of_static_file_from_other_directory_fails() {
    // Arrange: the same URL in code that the output has in a directory.
    let project = static_url(json!({"filenames": {"entry": "js/[name].mjs"}}));
    project.write(&[("game.wasm", "wasm")]);

    // Act: link.
    let error = project.link_error();

    // Assert: it fails instead of leaving a URL that leads to `js/game.wasm`.
    assert!(error.contains("names a static file"), "{error}");
}

#[test]
fn link_url_of_missing_file_fails() {
    // Arrange: a URL that nothing has a file for.
    let project =
        app("log(new URL('missing.wasm', import.meta.url));", json!({"url_assets": true}));

    // Act: link.
    let error = project.link_error();

    // Assert: it is named.
    assert!(error.contains("missing.wasm"), "{error}");
}

#[test]
fn check_url_counts_as_use_of_dep() {
    // Arrange: a library whose file is only used by URL.
    let files = [(
        "app/main.ts",
        "log(new URL('../media/a.png', import.meta.url).href);\nlog(new URL('static.png', import.meta.url).href);",
    )];
    let project = Project::new().library("//media", &[("media/a.png", "")], json!({})).library(
        "//app",
        &files,
        json!({"deps": {"//media": "//media"}}),
    );

    // Act: check the library.
    let result = project.check("//app");

    // Assert: the dep is used, and the file that the bundle may have as a static file is fine.
    assert!(result.is_ok(), "{result:?}");
}

/// What importing an SVG file as a data URL gives.
fn svg_data_url(svg: &str) -> String {
    let project = Project::new().library(
        "//app",
        &[("app/main.ts", "import icon from './icon.svg';\nlog(icon);"), ("app/icon.svg", svg)],
        json!({"exports": {".": "app/main.ts"}, "module_types": {".svg": "dataurl"}}),
    );
    project.run(Mode::Production).remove(0)
}

#[test]
fn link_svg_data_url_encodes_what_breaks_css() {
    // Arrange: an icon with everything that quoted or unquoted `url()` does not allow.
    let svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\">\n\t<g fill='url(#a)'/><!--\\é 1%--></svg>";

    // Act: import it, and a longer one for which text is shorter than Base64.
    let url = svg_data_url(&svg.replace("<!--", &format!("<!--{}", "a".repeat(200))));

    // Assert: only safe characters are left, and they decode to the file.
    let text = url.strip_prefix("data:image/svg+xml,").unwrap_or_else(|| panic!("{url}"));
    assert!(
        !text.contains(
            |character: char| " \"'()\\#\n\t".contains(character) || !character.is_ascii()
        ),
        "{text}"
    );
    assert!(text.contains("%0A%09<g%20fill=%27url%28%23a%29%27/><!--"), "{text}");
    assert!(text.ends_with("%5C%C3%A9%201%25--></svg>"), "{text}");
}

#[test]
fn link_svg_data_url_uses_shorter_encoding() {
    // Arrange: an image that is mostly characters to encode.
    let svg = "<svg>\"\"\"\"\"\"\"\"\"\"\"\"\"\"\"\"\"\"\"\"</svg>";

    // Act: import it.
    let url = svg_data_url(svg);

    // Assert: Base64 is shorter.
    assert!(url.starts_with("data:image/svg+xml;base64,"), "{url}");
}

#[test]
fn link_fail_on_warnings_reports_them() {
    // Arrange: code that Rolldown warns about.
    let project = |options| app("eval('1');\nlog('main');", options);

    // Act: link with and without the option.
    let logs = project(json!({})).run(Mode::Production);
    let error = project(json!({"fail_on_warnings": true})).link_error();

    // Assert: only the option makes it an error.
    assert_eq!(logs, ["main"]);
    assert!(error.contains("eval"), "{error}");
}

#[test]
fn link_lazy_barrel_keeps_behavior() {
    // Arrange: a barrel without side effects.
    let files = [
        ("ui/index.ts", "export { a } from './a';\nexport { b } from './b';"),
        ("ui/a.ts", "export const a = 'a';"),
        ("ui/b.ts", "export const b = 'b';"),
    ];
    let project = |lazy: bool| {
        Project::new()
            .library(
                "//ui",
                &files,
                json!({"name": "@app/ui", "exports": {".": "ui/index.ts"}, "side_effects": []}),
            )
            .library(
                "//app",
                &[("app/main.ts", "import { a } from '@app/ui';\nlog(a);")],
                json!({"deps": {"@app/ui": "//ui"}}),
            )
            .bundle(json!({"lazy_barrel": lazy}))
    };

    // Act: run it with and without the option.
    let logs = [true, false].map(|lazy| project(lazy).run(Mode::Production));

    // Assert: the result is the same.
    assert_eq!(logs, [["a"], ["a"]]);
}

#[test]
fn prebundled_plain_typescript_is_kept_as_it_is() {
    // Arrange: TypeScript that needs no options, and one that needs a constant.
    let code = "enum Size { Small }\nlog(String(Size.Small));";
    let plain = app(code, json!({}));
    let defined = Project::new().library(
        "//app",
        &[("app/main.ts", code)],
        json!({"define": {"FLAG": "true"}}),
    );

    // Act: prebundle both.
    for project in [&plain, &defined] {
        project.link(Form::Prebundled, Mode::Production).unwrap();
    }

    // Assert: only the second was compiled.
    let is_typescript = |project: &Project| {
        let index: Value = serde_json::from_str(
            &std::fs::read_to_string(project.root().join("out/0/index.json")).unwrap(),
        )
        .unwrap();
        index["modules"]["app/main.ts"]["is_typescript"].as_bool().unwrap()
    };
    assert!(is_typescript(&plain));
    assert!(!is_typescript(&defined));
}

#[test]
fn link_compiled_sourcemap_does_not_leak_cwd() {
    // Arrange: a compiled TS library whose root differs from the test process cwd.
    let project = Project::new()
        .library(
            "//app",
            &[("app/main.ts", "export const view: number = 1;\nlog(String(FLAG && view));")],
            json!({"define": {"FLAG": "true"}}),
        )
        .bundle(json!({"sourcemap": "file"}));

    // Act: collect sourcemap sources in both raw and prebundled forms.
    let sources = FORMS.map(|form| {
        let outputs = project.link(form, Mode::Production).unwrap();
        let map = outputs.iter().find(|output| output.filename().ends_with(".map")).unwrap();
        let map: Value = serde_json::from_slice(map.content_as_bytes()).unwrap();
        serde_json::from_value::<Vec<String>>(map["sources"].clone()).unwrap()
    });

    // Assert: compiled sources stay root-relative without leaking cwd.
    assert_eq!(sources, [vec!["app/main.ts"], vec!["app/main.ts"]]);
}

#[test]
fn link_url_assets_keeps_external_and_root_urls() {
    // Arrange: an app passing remote, protocol-relative, and root-relative URLs to `new URL`.
    let code = concat!(
        "log(new URL('https://example.com/a.wasm', import.meta.url));\n",
        "log(new URL('/api/a', import.meta.url));\n",
        "log(new URL('//cdn.example.com/a.wasm', import.meta.url));\n",
    );
    let project = app(code, json!({"url_assets": true}));

    // Act: link.
    let outputs = link(&project);

    // Assert: external and root-relative URLs remain intact.
    let js = output(&outputs, "app.mjs");
    assert!(js.contains("new URL(\"https://example.com/a.wasm\", import.meta.url)"), "{js}");
    assert!(js.contains("new URL(\"/api/a\", import.meta.url)"), "{js}");
    assert!(js.contains("new URL(\"//cdn.example.com/a.wasm\", import.meta.url)"), "{js}");
}
