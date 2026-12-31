//! The dev server links again after edits, and tells the page.

use anyhow::Result;
use rules_rolldown::dev::{Address, dev};
use rules_rolldown::plugin::rolldown::{HookAddonArgs, HookInjectionOutputReturn, HookUsage};
use rules_rolldown::plugin::{BundleContext, BundlePlugin, HostContext, LibraryPlugin, Registry};
use serde::Deserialize;
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::iter;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use test_support::Project;

const PAGE: &str = "<!doctype html><title>Game</title><body><script type=module src=app.mjs></script></BODY></html>";
const WASM: [u8; 8] = *b"\0asm\x01\0\0\0";
const TIMEOUT: Duration = Duration::from_secs(30);

/// A game with its own page, a binary, and a nested image that is not valid UTF-8.
fn game() -> Project {
    let project = Project::new()
        .library("//app", &[("app/main.ts", "log('main');")], json!({}))
        .bundle(json!({"static_files": {
            "index.html": "app/index.html",
            "game.wasm": "app/game.wasm",
            "img/hero.webp": "app/hero.webp",
        }}));
    project.write(&[("app/index.html", PAGE)]);
    fs::write(project.root().join("app/game.wasm"), WASM).unwrap();
    fs::write(project.root().join("app/hero.webp"), [0xff, 0xfe]).unwrap();
    project
}

fn spec(project: &Project) -> Value {
    let mut bundle = project.bundle.clone();
    bundle["libraries"] = json!(project.libraries);
    bundle["packages"] = json!(project.packages);
    bundle
}

/// Starts the dev server and returns its port. It runs until the test process exits.
fn start(project: &Project) -> u16 {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = Address { base: "/".into(), host: "127.0.0.1".into(), port };
    let root = project.root().to_path_buf();
    let spec_file = root.join("dev.json");
    fs::write(&spec_file, spec(project).to_string()).unwrap();
    thread::spawn(move || dev(&root, &spec_file, &registry(), &address).unwrap());
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        thread::sleep(Duration::from_millis(10));
    }
    port
}

/// The response headers and body for `path`.
fn get(port: u16, path: &str) -> (String, Vec<u8>) {
    request(port, &format!("GET {path} HTTP/1.1"))
}

fn request(port: u16, request: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(stream, "{request}\r\n\r\n").unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let end = response.windows(4).position(|window| window == b"\r\n\r\n").unwrap();
    (String::from_utf8(response[..end].to_vec()).unwrap(), response[end + 4..].to_vec())
}

/// Starts the code with the text of a file.
#[derive(Debug, Deserialize)]
struct Note {
    file: PathBuf,
}

impl BundlePlugin for Note {
    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::Banner
    }

    async fn banner(&self, _: &BundleContext, _: &HookAddonArgs) -> HookInjectionOutputReturn {
        Ok(Some(format!("// {}", fs::read_to_string(&self.file)?)))
    }
}

#[derive(Deserialize)]
struct Echo {}

impl LibraryPlugin for Echo {
    fn resolve(&self, specifier: &str) -> Result<Option<String>> {
        Ok(specifier.strip_prefix("virtual:msg/").map(|name| format!("msg/{name}.ts")))
    }

    fn load(&self, _ctx: &HostContext, path: &str) -> Result<Option<String>> {
        let text = path.strip_prefix("msg/").and_then(|name| name.strip_suffix(".ts"));
        Ok(text.map(|text| format!("export const msg = '{text}';")))
    }
}

fn registry() -> Registry {
    let mut registry = Registry::default();
    registry.library::<Echo>("echo").unwrap();
    registry.bundle::<Note, _>("note", |note, _, _| note).unwrap();
    registry
}

/// The JSON of server-sent events, as an open page gets them.
struct Events(BufReader<TcpStream>);

impl Events {
    fn open(port: u16) -> Events {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        write!(stream, "GET /__events?page HTTP/1.1\r\n\r\n").unwrap();
        Events(BufReader::new(stream))
    }

    /// The next state of the bundle.
    fn next(&mut self) -> Value {
        let mut lines = self.0.by_ref().lines().map(Result::unwrap);
        let events = lines.by_ref().filter_map(|line| {
            line.strip_prefix("data: ").map(|data| serde_json::from_str::<Value>(data).unwrap())
        });
        events.into_iter().find(|event| event.get("version").is_some()).unwrap()
    }
}

/// Replaces a file at once, as editors do.
fn edit(project: &Project, path: &str, content: &str) {
    project.write(&[("edited", content)]);
    fs::rename(project.root().join("edited"), project.root().join(path)).unwrap();
}

#[test]
fn dev_page_has_client_before_end_of_body() {
    // Arrange: a page of the project's own.
    let project = game();
    let port = start(&project);

    // Act: open it.
    let page = String::from_utf8(get(port, "/").1).unwrap();

    // Assert: only the client was added, and the page still ends as before.
    let (before, rest) = page.split_once("<script>").unwrap();
    assert!(PAGE.starts_with(before) && before.ends_with("</script>"), "{page}");
    assert!(rest.contains("/__events") && rest.ends_with("</script>\n</BODY></html>"), "{page}");
}

#[test]
fn dev_tells_page_about_edit_error_and_recovery() {
    // Arrange: an open page.
    let project = game();
    let port = start(&project);
    let mut events = Events::open(port);
    let first = events.next();
    let edit = |code| edit(&project, "app/main.ts", code);

    // Act: edit the code, break it, and repair it.
    edit("log('edited');");
    let edited = events.next();
    edit("log('broken'");
    let broken = events.next();
    let served = String::from_utf8(get(port, "/app.mjs").1).unwrap();
    edit("log('repaired');");
    let repaired = events.next();
    let latest = String::from_utf8(get(port, "/app.mjs").1).unwrap();

    // Assert: good code has a new version, and an error keeps what worked.
    assert_ne!(first["version"], edited["version"]);
    assert_eq!(edited["version"], broken["version"]);
    assert_ne!(broken["version"], repaired["version"]);
    assert!(broken["error"].as_str().unwrap().contains("app/main.ts"), "{broken}");
    assert_eq!([&first["error"], &edited["error"], &repaired["error"]], [&Value::Null; 3]);
    assert!(served.contains("edited") && latest.contains("repaired"), "{served}{latest}");
}

#[test]
fn dev_starts_with_broken_code() {
    // Arrange: code that never worked.
    let project = game();
    project.write(&[("app/main.ts", "log('broken'")]);
    let port = start(&project);
    let navigate = || request(port, "GET / HTTP/1.1\r\nAccept: text/html");

    // Act: open the page, and again after repairing the code.
    let broken = String::from_utf8(navigate().1).unwrap();
    let mut events = Events::open(port);
    let error = events.next();
    edit(&project, "app/main.ts", "log('repaired');");
    events.next();
    let repaired = String::from_utf8(navigate().1).unwrap();

    // Assert: a page is there to show the error, and then the real one.
    assert!(broken.contains("/__events") && !broken.contains("Game"), "{broken}");
    assert!(error["error"].is_string(), "{error}");
    assert!(repaired.contains("Game"), "{repaired}");
}

#[test]
fn dev_keeps_edit_made_while_it_starts() {
    // Arrange: a server that only just listens, and so still links for the first time.
    let project = game();
    let port = start(&project);

    // Act: edit the code right away, and wait until it is linked.
    edit(&project, "app/main.ts", "log('edited');");
    let is_linked =
        |_: &u32| String::from_utf8(get(port, "/app.mjs").1).unwrap().contains("edited");
    let attempts = (0..1000).inspect(|_| thread::sleep(Duration::from_millis(10)));

    // Assert: the edit was not lost.
    assert!(attempts.into_iter().any(|attempt| is_linked(&attempt)));
}

#[test]
fn dev_survives_file_that_is_half_written() {
    // Arrange: a running dev server.
    let project = game();
    let port = start(&project);
    let mut events = Events::open(port);
    events.next();

    // Act: write the first half of an edit, and the rest once that was linked.
    project.write(&[("app/main.ts", "log('whole'")]);
    let half = events.next();
    project.write(&[("app/main.ts", "log('whole');")]);
    // A file can also be seen empty, which is good code, so the last link may be a later one.
    let is_whole = |_: Value| String::from_utf8(get(port, "/app.mjs").1).unwrap().contains("whole");
    let whole = iter::repeat_with(|| events.next()).take(5).any(is_whole);

    // Assert: whatever was seen on the way, the whole edit is served.
    assert!(half["version"].is_string(), "{half}");
    assert!(whole);
}

#[test]
fn dev_links_again_after_edit_of_plugin_input() {
    // Arrange: a plugin that adds the text of a file to the code.
    let mut project = game();
    project.write(&[("note.txt", "first")]);
    project.bundle["plugins"] = json!([{
        "name": "note",
        "modes": ["development", "production"],
        "options": {"file": project.root().join("note.txt")},
        "inputs": ["note.txt"],
    }]);
    let port = start(&project);
    let load = || String::from_utf8(get(port, "/app.mjs").1).unwrap();
    let mut events = Events::open(port);
    events.next();

    // Act: load the code, edit the file, and load the code again.
    let before = load();
    edit(&project, "note.txt", "second");
    events.next();
    let after = load();

    // Assert: each has the text of its time.
    assert!(before.contains("// first") && after.contains("// second"), "{before}{after}");
}

#[test]
fn dev_links_again_after_edit_changes_wildcard_virtual_module() {
    // Arrange: a library with a plugin serving `virtual:msg/*`.
    let mut project = game();
    project.libraries[0]["plugins"] = json!([{
        "name": "echo",
        "modes": ["development", "production"],
        "virtual_modules": ["virtual:msg/*"],
    }]);
    project.write(&[("app/main.ts", "import { msg } from 'virtual:msg/one'; log(msg);")]);
    let port = start(&project);
    let load = || String::from_utf8(get(port, "/app.mjs").1).unwrap();
    let mut events = Events::open(port);
    events.next();

    // Act: import a different module under the wildcard.
    let before = load();
    edit(&project, "app/main.ts", "import { msg } from 'virtual:msg/two'; log(msg);");
    events.next();
    let after = load();

    // Assert: each has the module of its time.
    assert!(before.contains("one") && after.contains("two"), "{before}{after}");
}

/// A browser with the page of a project open, whose code calls `report`.
struct Page {
    browser: Child,
    reports: TcpListener,
}

impl Page {
    /// Opens the page of `project`, whose code may call `report(text)`.
    fn open(project: &Project) -> Page {
        let reports = TcpListener::bind("127.0.0.1:0").unwrap();
        reports.set_nonblocking(true).unwrap();
        let address = reports.local_addr().unwrap();
        let report = format!(
            "globalThis.report = (text) => {{ new Image().src = 'http://{address}/' + encodeURIComponent(text); }};
            new MutationObserver(() => {{
              const error = document.getElementById('rolldown-error');
              if (error) report('error ' + error.textContent.includes('app/main.ts'));
            }}).observe(document.documentElement, {{ childList: true }});"
        );
        let script = if project.bundle["format"] == "iife" { "app.js" } else { "app.mjs" };
        project.write(&[("app/index.html", &format!("<!doctype html><title>Game</title><link rel=stylesheet href=app.css><script>{report}</script><script type=module src={script}></script>"))]);
        let port = start(project);
        let program = env::var("ROLLDOWN_BROWSER").unwrap_or_else(|_| "google-chrome".into());
        let profile = project.root().join("profile");
        let browser = Command::new(program)
            .env("HOME", &profile)
            .args(["--headless=new", "--no-sandbox", "--no-first-run"])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("http://127.0.0.1:{port}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Page { browser, reports }
    }

    /// What the code reports next.
    fn next(&self) -> String {
        let start = Instant::now();
        let stream = loop {
            match self.reports.accept() {
                Ok((stream, _)) => break stream,
                Err(_) => assert!(start.elapsed() < TIMEOUT, "the page reported nothing"),
            }
            thread::sleep(Duration::from_millis(5));
        };
        stream.set_nonblocking(false).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let text = line.split(' ').nth(1).unwrap().trim_start_matches('/');
        text.replace("%20", " ")
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.browser.kill().ok();
        self.browser.wait().ok();
    }
}

#[test]
fn dev_page_reloads_and_shows_errors_in_browser() {
    // Arrange: code that accepts no edits, open in a browser.
    let project = game();
    project.write(&[("app/main.ts", "report('first');")]);
    let page = Page::open(&project);

    // Act: edit the code, break it, and repair it, each after the browser showed the last one.
    let first = page.next();
    edit(&project, "app/main.ts", "report('second');");
    let second = page.next();
    edit(&project, "app/main.ts", "broken(");
    let error = page.next();
    edit(&project, "app/main.ts", "report('third');");
    let third = page.next();

    // Assert: the page followed without anyone reloading it.
    assert_eq!([first, second, error, third], ["first", "second", "error true", "third"]);
}

/// An app with the code `main` that imports a label from another library.
fn counter(main: &str) -> Project {
    let project = game().library(
        "//ui",
        &[("ui/label.ts", "export const label: string = 'one';")],
        json!({"name": "ui", "exports": {".": "ui/label.ts"}}),
    );
    let mut project = project;
    project.libraries[0]["deps"] = json!({"ui": "//ui"});
    project.write(&[("app/main.ts", main)]);
    project
}

#[test]
fn dev_runs_accepted_edit_without_reload() {
    // Arrange: a module that accepts edits of its import, on a page that counts them.
    let project = counter(
        "import { label } from 'ui';
        let edits = 0;
        report(`${label} ${edits}`);
        import.meta.hot?.accept('ui', (latest) => { edits += 1; report(`${latest.label} ${edits}`); });",
    );
    let page = Page::open(&project);

    // Act: edit the import twice.
    let first = page.next();
    edit(&project, "ui/label.ts", "export const label: string = 'two';");
    let second = page.next();
    edit(&project, "ui/label.ts", "export const label: string = 'three';");
    let third = page.next();

    // Assert: the module got both, and its own state was not lost.
    assert_eq!([first, second, third], ["one 0", "two 1", "three 2"]);
}

#[test]
fn dev_runs_module_that_accepts_itself_again() {
    // Arrange: a module that hands its state on.
    let code = |text: &str| {
        format!(
            "import {{ label }} from 'ui';
            const runs: number = (import.meta.hot?.data.runs ?? 0) + 1;
            report(`{text} ${{label}} ${{runs}}`);
            import.meta.hot?.dispose((data) => {{ data.runs = runs; }});
            import.meta.hot?.accept();"
        )
    };
    let project = counter(&code("a"));
    let page = Page::open(&project);

    // Act: edit it, then break it, repair it, and edit what it imports.
    let first = page.next();
    edit(&project, "app/main.ts", &code("b"));
    let edited = page.next();
    edit(&project, "app/main.ts", "broken(");
    let error = page.next();
    edit(&project, "app/main.ts", &code("c"));
    let repaired = page.next();
    edit(&project, "ui/label.ts", "export const label: string = 'two';");
    let imported = page.next();

    // Assert: each edit ran the module once more on the same page.
    let expected = ["a one 1", "b one 2", "error true", "c one 3", "c two 4"];
    assert_eq!([first, edited, error, repaired, imported], expected);
}

#[test]
fn dev_loads_module_that_an_edit_starts_to_import() {
    // Arrange: a module that accepts its edits, and one that nothing imports yet.
    let project = counter("report('first'); import.meta.hot?.accept();");
    let page = Page::open(&project);
    let first = page.next();

    // Act: import it when the module runs, and then only later.
    edit(
        &project,
        "app/main.ts",
        "import { label } from 'ui'; report(label); import.meta.hot?.accept();",
    );
    let imported = page.next();
    edit(
        &project,
        "app/main.ts",
        "import('ui').then(({ label }) => report(`later ${label}`)); import.meta.hot?.accept();",
    );
    let later = page.next();

    // Assert: both work.
    assert_eq!([first, imported, later], ["first", "one", "later one"]);
}

#[test]
fn dev_reloads_page_after_edit_of_package() {
    // Arrange: an npm package that the code imports.
    let mut project = game().package(
        "greet@1.0.0",
        &[("package.json", "{\"main\": \"index.js\"}"), ("index.js", "exports.text = 'one';")],
        json!({}),
    );
    project.libraries[0]["deps"] = json!({"greet": "greet@1.0.0"});
    project.write(&[("app/main.ts", "import { text } from 'greet'; report(text);")]);
    let page = Page::open(&project);

    // Act: edit a file of the package.
    let first = page.next();
    edit(&project, "npm/greet@1.0.0/index.js", "exports.text = 'two';");
    let second = page.next();

    // Assert: the page has the edit.
    assert_eq!([first, second], ["one", "two"]);
}

#[test]
fn dev_reloads_page_of_script() {
    // Arrange: a bundle that is not a module.
    let mut project = counter("report('first'); import.meta.hot?.accept();");
    project.bundle["format"] = json!("iife");
    let page = Page::open(&project);

    // Act: edit it.
    let first = page.next();
    edit(&project, "app/main.ts", "report('second'); import.meta.hot?.accept();");
    let second = page.next();

    // Assert: the page has the edit.
    assert_eq!([first, second], ["first", "second"]);
}

#[test]
fn dev_replaces_styles_without_reload() {
    // Arrange: a page that reports its color whenever a stylesheet loads.
    let mut project = game();
    project.write(&[
        ("app/main.ts", "import './app.css';
            let count = 0;
            const show = () => { count += 1; report(`${getComputedStyle(document.documentElement).color} ${count}`); };
            show();
            document.addEventListener('load', (event) => {
              if ((event.target as Element).tagName === 'LINK') show();
            }, true);"),
        ("app/app.css", "html { color: rgb(1, 1, 1); }"),
    ]);
    project.libraries[0]["srcs"]["app/app.css"] = json!("app/app.css");
    project.libraries[0]["exports"] = json!({".": "app/main.ts"});
    let page = Page::open(&project);

    // Act: edit the stylesheet.
    let first = page.next();
    edit(&project, "app/app.css", "html { color: rgb(2, 2, 2); }");
    let second = page.next();

    // Assert: the same page has the new color.
    let colors = [first, second].map(|report| report.replace("%2C", ","));
    assert_eq!(colors, ["rgb(1, 1, 1) 1", "rgb(2, 2, 2) 2"]);
}

#[test]
fn dev_replaces_styles_after_npm_import_edit() {
    // Arrange: a stylesheet importing CSS from an npm package.
    let mut project = game().package(
        "theme@1.0.0",
        &[
            ("package.json", r#"{"exports":{"./colors.css":"./colors.css"}}"#),
            ("colors.css", "html { color: rgb(1, 1, 1); }"),
        ],
        json!({}),
    );
    project.write(&[
        (
            "app/main.ts",
            "import './app.css';
            let count = 0;
            const show = () => { count += 1; report(`${getComputedStyle(document.documentElement).color} ${count}`); };
            show();
            document.addEventListener('load', (event) => {
              if ((event.target as Element).tagName === 'LINK') show();
            }, true);",
        ),
        ("app/app.css", "@import 'theme/colors.css';"),
    ]);
    project.libraries[0]["deps"] = json!({"theme": "theme@1.0.0"});
    project.libraries[0]["srcs"]["app/app.css"] = json!("app/app.css");
    project.libraries[0]["exports"] = json!({".": "app/main.ts"});
    let page = Page::open(&project);

    // Act: edit the imported npm stylesheet.
    let first = page.next();
    edit(&project, "npm/theme@1.0.0/colors.css", "html { color: rgb(2, 2, 2); }");
    let second = page.next();

    // Assert: the same page updates with the edited npm stylesheet.
    let colors = [first, second].map(|report| report.replace("%2C", ","));
    assert_eq!(colors, ["rgb(1, 1, 1) 1", "rgb(2, 2, 2) 2"]);
}

#[test]
fn dev_serves_binary_files_with_plain_types() {
    // Arrange: a running dev server.
    let project = game();
    let port = start(&project);

    // Act: request a binary, a nested image, and a script.
    let (wasm, wasm_body) = get(port, "/game.wasm");
    let (image, image_body) = get(port, "/img/hero.webp");
    let (script, _) = get(port, "/app.mjs");

    // Assert: bodies are intact, and only text names a charset.
    assert!(wasm.contains("Content-Type: application/wasm\r\n"), "{wasm}");
    assert!(image.contains("Content-Type: image/webp\r\n"), "{image}");
    assert!(script.contains("Content-Type: text/javascript; charset=utf-8\r\n"), "{script}");
    assert_eq!((wasm_body, image_body), (WASM.to_vec(), vec![0xff, 0xfe]));
}

#[test]
fn dev_answers_while_another_connection_is_idle() {
    // Arrange: a connection that never sends a request, as browsers open in advance.
    let project = game();
    let port = start(&project);
    let _idle = TcpStream::connect(("127.0.0.1", port)).unwrap();

    // Act: request the page.
    let (headers, _) = get(port, "/");

    // Assert: it is answered.
    assert!(headers.starts_with("HTTP/1.1 200 OK"), "{headers}");
}

#[test]
fn dev_answers_range_requests() {
    // Arrange: a recording to seek in, with a space in its name.
    let project = game().bundle(json!({"static_files": {"my song.mp3": "app/song.mp3"}}));
    project.write(&[("app/song.mp3", "0123456789")]);
    let port = start(&project);
    let get_range =
        |range: &str| request(port, &format!("GET /my%20song.mp3 HTTP/1.1\r\nRange: {range}"));

    // Act: ask for a middle part, the rest, the last bytes, and a part past the end.
    let responses = ["bytes=2-4", "bytes=7-", "bytes=-2", "bytes=10-"].map(get_range);

    // Assert: each part comes with its position in the file.
    let [middle, rest, last, past] = &responses;
    assert!(middle.0.starts_with("HTTP/1.1 206 ") && middle.0.contains("bytes 2-4/10"));
    assert!(past.0.starts_with("HTTP/1.1 416 ") && past.0.contains("bytes */10"), "{}", past.0);
    let bodies = [middle, rest, last, past].map(|(_, body)| String::from_utf8_lossy(body));
    assert_eq!(bodies, ["234", "789", "89", ""]);
}

#[test]
fn dev_answers_head_without_body() {
    // Arrange: a running dev server.
    let project = game();
    let port = start(&project);

    // Act: ask only for the headers of a file.
    let (headers, body) = request(port, "HEAD /game.wasm HTTP/1.1");

    // Assert: the size is there and the content is not.
    assert!(headers.contains("Content-Length: 8\r\n"), "{headers}");
    assert!(body.is_empty());
}

#[test]
fn dev_follows_generated_file_that_moves() {
    // Arrange: a running dev server whose spec is a symlink, as in a build output directory.
    let mut project = game();
    let port = start(&project);
    let mut events = Events::open(port);
    events.next();
    let before = get(port, "/game.wasm").1;
    project.write(&[("rebuilt/game.wasm", "new")]);
    project.bundle["static_files"]["game.wasm"] = json!("rebuilt/game.wasm");
    project.write(&[("rebuilt/dev.json", &spec(&project).to_string())]);

    // Act: point the spec at a build that wrote the binary somewhere else.
    fs::remove_file(project.root().join("dev.json")).unwrap();
    symlink(project.root().join("rebuilt/dev.json"), project.root().join("dev.json")).unwrap();
    events.next();
    let after = get(port, "/game.wasm").1;

    // Assert: the new binary is served.
    assert_eq!((before, after), (WASM.to_vec(), b"new".to_vec()));
}

#[test]
fn dev_drops_deleted_static_file_after_restart() {
    // Arrange: a running server with a static file that will be removed on rebuild.
    let mut project = game();
    let port = start(&project);
    let mut events = Events::open(port);
    events.next();
    let before = get(port, "/game.wasm").0;
    project.bundle["static_files"].as_object_mut().unwrap().remove("game.wasm");
    project.write(&[("rebuilt/dev.json", &spec(&project).to_string())]);

    // Act: replace the spec so the server restarts without `game.wasm`.
    fs::rename(project.root().join("rebuilt/dev.json"), project.root().join("dev.json")).unwrap();
    events.next();
    let after = get(port, "/game.wasm").0;

    // Assert: the removed file is no longer served.
    assert!(before.starts_with("HTTP/1.1 200"), "{before}");
    assert!(after.starts_with("HTTP/1.1 404"), "{after}");
}

#[test]
fn dev_recovers_after_peer_conflict_removed() {
    // Arrange: a package needing a single `shared`, with two versions declared as deps.
    let mut project = game()
        .package(
            "user@1.0.0",
            &[
                ("package.json", r#"{"main":"index.js","peerDependencies":{"shared":"*"}}"#),
                ("index.js", "exports.ok = true;"),
            ],
            json!({}),
        )
        .package(
            "shared@1.0.0",
            &[("package.json", r#"{"main":"index.js"}"#), ("index.js", "exports.v = 1;")],
            json!({}),
        )
        .package(
            "shared@2.0.0",
            &[("package.json", r#"{"main":"index.js"}"#), ("index.js", "exports.v = 2;")],
            json!({}),
        );
    project.libraries[0]["deps"] = json!({
        "user": "user@1.0.0",
        "shared-one": "shared@1.0.0",
        "shared-two": "shared@2.0.0",
    });
    project.write(&[("app/main.ts", "import 'user'; import 'shared-one';")]);
    let port = start(&project);
    let mut events = Events::open(port);
    let initial = events.next();

    // Act: introduce a second copy of `shared`, then remove it.
    edit(&project, "app/main.ts", "import 'user'; import 'shared-one'; import 'shared-two';");
    let conflict = events.next();
    edit(&project, "app/main.ts", "import 'user'; import 'shared-one';");
    let recovered = events.next();

    // Assert: the conflict fails and removing the duplicate recovers.
    assert!(initial["error"].is_null(), "{initial}");
    assert!(conflict["error"].as_str().unwrap_or("").contains("single `shared`"), "{conflict}");
    assert!(recovered["error"].is_null(), "{recovered}");
}

#[test]
fn dev_switches_peer_package_version_without_false_conflict() {
    // Arrange: a server starting with `shared@2.0.0`, with `user` and `shared@1.0.0` also declared.
    let mut project = game()
        .package(
            "user@1.0.0",
            &[
                ("package.json", r#"{"main":"index.js","peerDependencies":{"shared":"*"}}"#),
                ("index.js", "exports.ok = true;"),
            ],
            json!({}),
        )
        .package(
            "shared@1.0.0",
            &[("package.json", r#"{"main":"index.js"}"#), ("index.js", "exports.v = 1;")],
            json!({}),
        )
        .package(
            "shared@2.0.0",
            &[("package.json", r#"{"main":"index.js"}"#), ("index.js", "exports.v = 2;")],
            json!({}),
        );
    project.libraries[0]["deps"] = json!({
        "user": "user@1.0.0",
        "shared-one": "shared@1.0.0",
        "shared-two": "shared@2.0.0",
    });
    project.write(&[("app/main.ts", "import { v } from 'shared-two'; report(String(v));")]);
    let port = start(&project);
    let mut events = Events::open(port);
    let initial = events.next();

    // Act: switch from `shared@2.0.0` to `user` + `shared@1.0.0`.
    edit(
        &project,
        "app/main.ts",
        "import { ok } from 'user'; import { v } from 'shared-one'; report(String(ok) + v);",
    );
    let switched = events.next();

    // Assert: no stale `shared@2.0.0` triggers a false peer conflict.
    assert!(initial["error"].is_null(), "{initial}");
    assert!(switched["error"].is_null(), "{switched}");
}

#[test]
fn dev_restarts_when_package_manifest_changes() {
    // Arrange: an npm package whose `main` points at `one.js`.
    let mut project = game().package(
        "greet@1.0.0",
        &[
            ("package.json", r#"{"main":"one.js"}"#),
            ("one.js", "exports.text = 'one';"),
            ("two.js", "exports.text = 'two';"),
        ],
        json!({}),
    );
    project.libraries[0]["deps"] = json!({"greet": "greet@1.0.0"});
    project.write(&[("app/main.ts", "import { text } from 'greet'; report(text);")]);
    let port = start(&project);
    let mut events = Events::open(port);
    events.next();
    let before = String::from_utf8(get(port, "/app.mjs").1).unwrap();

    // Act: point `package.json` at `two.js`.
    edit(&project, "npm/greet@1.0.0/package.json", r#"{"main":"two.js"}"#);
    events.next();
    let after = String::from_utf8(get(port, "/app.mjs").1).unwrap();

    // Assert: the server rebuilt against the new manifest.
    assert!(before.contains("one") && after.contains("two"), "{before}{after}");
}

#[test]
fn dev_reloads_js_edit_when_bundle_has_dynamic_styles() {
    // Arrange: an app that lazily imports a module with its own stylesheet.
    let mut project = game();
    project.write(&[
        ("app/main.ts", "report('first'); globalThis.loadLazy = () => import('./lazy'); import.meta.hot?.accept();"),
        ("app/lazy.ts", "import './lazy.css'; export const value = 1;"),
        ("app/lazy.css", "html { color: rgb(3, 3, 3); }"),
    ]);
    project.libraries[0]["srcs"]["app/lazy.ts"] = json!("app/lazy.ts");
    project.libraries[0]["srcs"]["app/lazy.css"] = json!("app/lazy.css");
    let port = start(&project);
    let mut events = Events::open(port);
    events.next();

    // Act: edit the entry JS module.
    edit(
        &project,
        "app/main.ts",
        "report('second'); globalThis.loadLazy = () => import('./lazy'); import.meta.hot?.accept();",
    );
    let event = events.next();

    // Assert: the update requests a reload instead of applying an unwrapped HMR patch.
    assert_eq!(event["isHot"], false, "{event}");
}

#[test]
fn hmr_runtime_reloads_cycles_and_dedupes_multi_dep_accept() {
    // Arrange: a minimal DevRuntime stub loaded with the real `hmr.js` in a browser.
    let hmr = include_str!("../src/hmr.js");
    let script = format!(
        r#"<!doctype html><script>
        let importers = {{}};
        let versions = {{}};
        let events = [];
        class DevRuntime {{
          getImporters(id) {{ return importers[id] ?? []; }}
          isExecuted() {{ return true; }}
          hasFactory() {{ return true; }}
          removeModuleCache(id) {{ events.push(`remove:${{id}}`); }}
          initModule(id) {{ events.push(`init:${{id}}`); return `${{id}}@${{versions[id]}}`; }}
        }}
        {hmr}
        const rt = globalThis.__rolldown_runtime__;
        importers = {{ a: ['b'], b: ['a'] }};
        const cycleOk = rt.applyEdit(['a']);
        importers = {{ a: ['main'], b: ['main'], main: [] }};
        versions = {{ a: 2, b: 2 }};
        events = [];
        const mainHot = rt.hooks.createModuleHotContext('main');
        const calls = [];
        mainHot.accept(['a', 'b'], (mods) => {{ calls.push([mods, [...events]]); }});
        const multiOk = rt.applyEdit(['a', 'b']);
        importers = {{ a: ['b'], b: ['a'] }};
        const cycleDisposed = [];
        const cycleCallbacks = [];
        const aHot = rt.hooks.createModuleHotContext('a');
        aHot.dispose(() => cycleDisposed.push('a'));
        aHot.accept('b', () => cycleCallbacks.push('a->b'));
        const cycleAcceptOk = rt.applyEdit(['a']);
        importers = {{ a: [], b: ['a'] }};
        const simDisposed = [];
        const simCallbacks = [];
        const simAHot = rt.hooks.createModuleHotContext('a');
        simAHot.dispose(() => simDisposed.push('a'));
        simAHot.accept('b', () => simCallbacks.push('a->b'));
        const simOk = rt.applyEdit(['a', 'b']);
        importers = {{ child: ['parent'], parent: [] }};
        const disposed = [];
        const childHot = rt.hooks.createModuleHotContext('child');
        childHot.dispose(() => disposed.push('v1'));
        const parentHot = rt.hooks.createModuleHotContext('parent');
        parentHot.accept('child', () => {{}});
        const firstDisposeOk = rt.applyEdit(['child']);
        const secondDisposeOk = rt.applyEdit(['child']);
        report(JSON.stringify({{
          cycleOk,
          multiOk,
          calls,
          cycleAcceptOk,
          cycleDisposed,
          cycleCallbacks,
          simOk,
          simDisposed,
          simCallbacks,
          firstDisposeOk,
          secondDisposeOk,
          disposed,
        }}));
        </script>"#
    );
    let reports = TcpListener::bind("127.0.0.1:0").unwrap();
    reports.set_nonblocking(true).unwrap();
    let report_addr = reports.local_addr().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let server_addr = server.local_addr().unwrap();
    let page = script.replace(
        "report(",
        &format!("((text) => {{ new Image().src = 'http://{report_addr}/' + encodeURIComponent(text); }})("),
    );
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            if reader.read_line(&mut first).unwrap_or(0) == 0 {
                continue;
            }
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap_or(0) > 0 && header != "\r\n" {
                header.clear();
            }
            let (status, body) = if first.starts_with("GET / ") {
                ("200 OK", page.as_str())
            } else {
                ("404 Not Found", "")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let program = env::var("ROLLDOWN_BROWSER").unwrap_or_else(|_| "google-chrome".into());
    let profile = Project::new();
    let browser = Command::new(program)
        .env("HOME", profile.root())
        .args(["--headless=new", "--no-sandbox", "--no-first-run"])
        .arg(format!("--user-data-dir={}", profile.root().display()))
        .arg(format!("http://{server_addr}/"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let page_guard = Page { browser, reports };

    // Act: read the browser's report.
    let encoded = page_guard.next();
    let decoded = encoded
        .replace("%7B", "{")
        .replace("%7D", "}")
        .replace("%22", "\"")
        .replace("%3A", ":")
        .replace("%2C", ",")
        .replace("%5B", "[")
        .replace("%5D", "]")
        .replace("%40", "@");
    let reported: Value = serde_json::from_str(&decoded).unwrap();

    // Assert: pure cycle reloads, multi-dep accept fires once after both modules init,
    // and outdated importers neither dispose nor fire stale accept callbacks.
    assert_eq!(reported["cycleOk"], false, "{reported}");
    assert_eq!(reported["multiOk"], true, "{reported}");
    assert_eq!(
        reported["calls"],
        json!([[["a@2", "b@2"], ["remove:a", "remove:b", "init:a", "init:b"]]]),
        "{reported}"
    );
    assert_eq!(reported["cycleAcceptOk"], false, "{reported}");
    assert_eq!(reported["cycleDisposed"], json!([]), "{reported}");
    assert_eq!(reported["cycleCallbacks"], json!([]), "{reported}");
    assert_eq!(reported["simOk"], false, "{reported}");
    assert_eq!(reported["simDisposed"], json!([]), "{reported}");
    assert_eq!(reported["simCallbacks"], json!([]), "{reported}");
    assert_eq!(reported["firstDisposeOk"], true, "{reported}");
    assert_eq!(reported["secondDisposeOk"], true, "{reported}");
    assert_eq!(reported["disposed"], json!(["v1"]), "{reported}");
}
