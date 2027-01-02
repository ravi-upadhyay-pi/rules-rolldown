//! Runs linked test bundles in Node, in Node with a simulated DOM, or in a real browser.

use crate::engine::{Engine, Event};
use crate::link::write;
use crate::manifest::Bundle;
use crate::spec::read_bundle_spec;
use crate::plugin::Registry;
use crate::serve::{Response, serve};
use crate::watch::{Watcher, watch};
use anyhow::{Context, Error, Result, bail, ensure};
use clap::{Args, ValueEnum};
use rolldown_common::Output;
use rolldown_sourcemap::SourceMap;
use serde::Deserialize;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[derive(Args, Clone)]
pub struct TestOptions {
    /// Entry names to run, in order.
    pub entries: Vec<String>,
    #[arg(long, value_enum)]
    env: Environment,
    #[arg(long, default_value = "node")]
    node: PathBuf,
    /// Script that runs tests in a simulated DOM.
    #[arg(long)]
    dom: Option<PathBuf>,
    /// Browser command; defaults to `$ROLLDOWN_BROWSER`, then `google-chrome`.
    #[arg(long)]
    browser: Option<String>,
    /// Saves a PNG of each page in the temporary directory.
    #[arg(long)]
    screenshot: bool,
}

#[derive(Clone, Copy, Eq, PartialEq, ValueEnum)]
enum Environment {
    Node,
    HappyDom,
    Browser,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum BrowserResult {
    Passed,
    Failed { error: String },
}

const BROWSER_TIMEOUT: Duration = Duration::from_secs(60);
const WAIT_INTERVAL: Duration = Duration::from_millis(5);

/// Imports the test named by the last argument and unrefs leaked message ports once it settles.
///
/// React's `act` leaves message ports open, which would otherwise keep Node running forever.
const RUN_IN_NODE: &str = r#"
import { pathToFileURL } from "node:url";
const { MessageChannel } = globalThis;
const ports = [];
globalThis.MessageChannel = class extends MessageChannel {
  constructor() {
    super();
    ports.push(new WeakRef(this.port1), new WeakRef(this.port2));
  }
};
try {
  await import(pathToFileURL(process.argv.at(-1)).href);
} finally {
  for (const ref of ports) ref.deref()?.unref();
}
"#;

/// Runs each entry of a linked bundle; it passes when its module finishes loading, and nothing is
/// thrown or rejected without being handled.
pub fn test(bundle: &Path, options: &TestOptions) -> Result<()> {
    run_all(&Run { bundle, options, is_cancelled: &AtomicBool::new(false) })
}

/// One run of a bundle's tests.
struct Run<'a> {
    /// Directory with the linked bundle.
    bundle: &'a Path,
    options: &'a TestOptions,
    /// Set to stop what is running.
    is_cancelled: &'a AtomicBool,
}

impl Run<'_> {
    /// Runs a program until it exits or the run is cancelled.
    fn wait(&self, child: &mut Child) -> Result<ExitStatus> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            self.check(child)?;
            thread::sleep(WAIT_INTERVAL);
        }
    }

    /// Fails, and stops `child`, if the run is cancelled.
    fn check(&self, child: &mut Child) -> Result<()> {
        if self.is_cancelled.load(Ordering::Relaxed) {
            child.kill()?;
            child.wait()?;
            bail!("cancelled");
        }
        Ok(())
    }
}

/// Runs the tests of the bundle described by `spec`, and again after every change. Without entries in
/// `options` it runs all.
pub fn watch_tests(
    root: &Path,
    spec: &Path,
    registry: &Registry,
    options: TestOptions,
) -> Result<()> {
    let bundle = read_bundle_spec(spec)?;
    let tests =
        Tests { root: root.into(), options, engine: Mutex::default(), running: Mutex::default() };
    watch(root, spec, registry, bundle, &tests)
}

struct Tests {
    root: PathBuf,
    options: TestOptions,
    /// Links again until it is dropped.
    engine: Mutex<Option<Engine>>,
    running: Mutex<Option<Running>>,
}

/// A run in a thread of its own. Dropping it stops the run.
struct Running {
    is_cancelled: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.is_cancelled.store(true, Ordering::Relaxed);
        self.thread.take().map(JoinHandle::join);
    }
}

impl Tests {
    /// Stops the last run, whose code is outdated, and starts one with `outputs`.
    fn run(&self, bundle: &Bundle, outputs: &[Output]) -> Result<()> {
        let directory = tempfile::tempdir()?;
        write(&self.root, bundle, outputs, directory.path())?;
        let is_cancelled = Arc::new(AtomicBool::new(false));
        let (mut options, cancelled) = (self.options.clone(), Arc::clone(&is_cancelled));
        if options.entries.is_empty() {
            options.entries = bundle.entries.keys().cloned().collect();
        }
        self.stop();
        let thread = thread::spawn(move || {
            let run = Run { bundle: directory.path(), options: &options, is_cancelled: &cancelled };
            let result = run_all(&run);
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            match result {
                Ok(()) => {
                    let count = options.entries.len();
                    println!("{count} of {count} tests passed, waiting for changes")
                }
                Err(error) => println!("{error:#}, waiting for changes"),
            }
        });
        *self.running() = Some(Running { is_cancelled, thread: Some(thread) });
        Ok(())
    }

    fn stop(&self) {
        self.running().take();
    }

    fn running(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, error: &Error) {
        self.stop();
        println!("{error:#}\nnothing to run, waiting for changes");
    }
}

impl Watcher for Tests {
    fn is_hot(&self, _bundle: &Bundle) -> bool {
        false
    }

    fn restart(&self) {
        *self.engine.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn start(&self, engine: Result<Engine>) {
        match engine {
            Ok(engine) => {
                *self.engine.lock().unwrap_or_else(PoisonError::into_inner) = Some(engine);
            }
            Err(error) => self.fail(&error),
        }
    }

    fn handle(&self, bundle: &Bundle, event: Event) {
        let Event::Linked(linked) = event else {
            return;
        };
        let started = linked.and_then(|linked| self.run(bundle, &linked.outputs));
        if let Err(error) = started {
            self.fail(&error);
        }
    }
}

fn run_all(run: &Run) -> Result<()> {
    let args = run.options;
    ensure!(
        args.env == Environment::Browser || !args.screenshot,
        "screenshots need `env = \"browser\"`"
    );
    if args.env == Environment::HappyDom {
        return run_in_dom(run);
    }
    let start = if args.env == Environment::Node { run_in_node } else { run_in_browser };
    let mut failed = 0;
    for entry in &args.entries {
        if run.is_cancelled.load(Ordering::Relaxed) {
            break;
        }
        match start(run, entry) {
            Ok(()) => {}
            Err(_) if run.is_cancelled.load(Ordering::Relaxed) => break,
            Err(error) => {
                eprintln!("{error:#}");
                failed += 1;
            }
        }
    }
    match failed {
        0 => Ok(()),
        failed => bail!("{failed} of {} tests failed", args.entries.len()),
    }
}

/// Node with stacks that name the original files.
fn node(args: &TestOptions) -> Command {
    let mut command = Command::new(&args.node);
    command.arg("--enable-source-maps");
    command
}

fn run_in_node(run: &Run, entry: &str) -> Result<()> {
    let args = run.options;
    let test = fs::canonicalize(run.bundle.join(format!("{entry}.mjs")))?;
    let mut command = node(args);
    command.args(["--input-type=module", "--eval", RUN_IN_NODE]);
    command.arg(test);
    let child = command.spawn();
    let status =
        run.wait(&mut child.with_context(|| format!("running {}", args.node.display()))?)?;
    ensure!(status.success(), "{entry} failed: {status}");
    Ok(())
}

/// One process runs every entry, as each gets a context of its own.
fn run_in_dom(run: &Run) -> Result<()> {
    let args = run.options;
    let dom = args.dom.as_ref().context("`--env happy-dom` needs `--dom`")?;
    let mut command = node(args);
    // The script loads tests as modules of another context.
    command.args(["--experimental-vm-modules", "--disable-warning=ExperimentalWarning"]);
    command.arg(dom).arg(fs::canonicalize(run.bundle)?).args(&args.entries);
    let child = command.spawn();
    let status =
        run.wait(&mut child.with_context(|| format!("running {}", args.node.display()))?)?;
    ensure!(status.success(), "tests failed: {status}");
    Ok(())
}

fn run_in_browser(run: &Run, entry: &str) -> Result<()> {
    let args = run.options;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let origin = format!("http://{}/", listener.local_addr()?);
    let (sender, results) = mpsc::channel();
    let site = Arc::new(Site {
        bundle: run.bundle.into(),
        origin: origin.clone(),
        page: page(run.bundle, entry, args.screenshot),
        result: Mutex::new(sender),
        is_finished: Mutex::new(false),
        finished: Condvar::new(),
        maps: Mutex::default(),
    });
    let server_site = Arc::clone(&site);
    let is_over = Arc::new(AtomicBool::new(false));
    let server_is_over = Arc::clone(&is_over);
    let address = listener.local_addr()?;
    let server = thread::spawn(move || {
        serve(&listener, &server_is_over, |request| {
            server_site
                .respond(&request.path, &request.body)
                .map_or(Response::NotFound, Response::Found)
        })
    });
    let result = open_browser(run, entry, &origin, &results);
    site.finish();
    is_over.store(true, Ordering::Relaxed);
    let _ = TcpStream::connect(address);
    let _ = server.join();
    result
}

/// Opens the page of a test, and waits for its result.
fn open_browser(
    run: &Run,
    entry: &str,
    url: &str,
    results: &Receiver<BrowserResult>,
) -> Result<()> {
    let args = run.options;
    let (mut command, _profile) = browser(args)?;
    let screenshot = args.screenshot.then(|| {
        let name = format!("{}-{}.png", entry.replace('/', "-"), process::id());
        env::temp_dir().join(name)
    });
    if let Some(image) = &screenshot {
        command.arg(format!("--screenshot={}", image.display()));
    }
    let mut child = BrowserChild(command.arg(url).spawn().context("starting the browser")?);
    let start = Instant::now();
    let result = loop {
        match results.recv_timeout(WAIT_INTERVAL) {
            Err(RecvTimeoutError::Timeout) if start.elapsed() < BROWSER_TIMEOUT => {
                run.check(&mut child.0)?;
                if let Some(status) = child.0.try_wait()? {
                    break results
                        .try_recv()
                        .map_err(|_| anyhow::anyhow!("{entry}: browser exited with {status}"));
                }
            }
            result => {
                break result.map_err(|_| {
                    anyhow::anyhow!("{entry} did not finish within {BROWSER_TIMEOUT:?}")
                });
            }
        }
    };
    if let (Ok(BrowserResult::Passed), Some(image)) = (&result, &screenshot) {
        // It takes the picture once the page is loaded, which the test's end allows, and exits.
        wait(run, &mut child.0, BROWSER_TIMEOUT)?;
        ensure!(image.is_file(), "no screenshot for {entry}");
        println!("screenshot: {}", image.display());
    }
    drop(child);
    match result {
        Ok(BrowserResult::Passed) => Ok(()),
        Ok(BrowserResult::Failed { error }) => bail!("{entry} failed in the browser:\n{error}"),
        Err(error) => Err(error),
    }
}

/// Kills and reaps the browser on every exit path, including timeout and cancellation.
struct BrowserChild(Child);

impl Drop for BrowserChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }
}

/// Waits for a process that is about to exit, unless cancelled or past `timeout`.
fn wait(run: &Run, child: &mut Child, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        run.check(child)?;
        ensure!(start.elapsed() < timeout, "the browser did not exit within {timeout:?}");
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// What the browser sees while it runs a test.
struct Site {
    bundle: PathBuf,
    origin: String,
    page: String,
    result: Mutex<Sender<BrowserResult>>,
    is_finished: Mutex<bool>,
    finished: Condvar,
    /// Source maps of scripts that were in a stack, by path.
    maps: Mutex<HashMap<String, Option<SourceMap>>>,
}

impl Site {
    fn respond(&self, path: &str, body: &str) -> Option<Vec<u8>> {
        match path {
            "" => Some(self.page.clone().into_bytes()),
            "__console" => {
                println!("{}", self.map_stack(body));
                Some(Vec::new())
            }
            "__result" => {
                let result = self.result.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = result.send(self.parse_result(body));
                self.finish();
                Some(Vec::new())
            }
            // An image that keeps the page from being loaded, and so from being photographed.
            "__finished" => {
                let mut is_finished =
                    self.is_finished.lock().unwrap_or_else(PoisonError::into_inner);
                while !*is_finished {
                    is_finished =
                        self.finished.wait(is_finished).unwrap_or_else(PoisonError::into_inner);
                }
                None
            }
            path => {
                if !crate::link::is_relative_output_path(path) {
                    return None;
                }
                let root = fs::canonicalize(&self.bundle).ok()?;
                let file = fs::canonicalize(root.join(path)).ok()?;
                file.starts_with(&root).then(|| fs::read(file).ok()).flatten()
            }
        }
    }

    fn parse_result(&self, body: &str) -> BrowserResult {
        match serde_json::from_str(body) {
            Ok(BrowserResult::Passed) => BrowserResult::Passed,
            Ok(BrowserResult::Failed { error }) => {
                BrowserResult::Failed { error: self.map_stack(&error) }
            }
            Err(error) => {
                BrowserResult::Failed { error: format!("invalid browser result ({error}): {body}") }
            }
        }
    }

    fn finish(&self) {
        *self.is_finished.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.finished.notify_all();
    }

    /// Replaces positions in the bundle's scripts, such as `http://…/a.mjs:1:2`, with the original.
    fn map_stack(&self, text: &str) -> String {
        let mut parts = text.split(self.origin.as_str());
        let mut mapped = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let end = part.find([')', '\n', ' ']).unwrap_or(part.len());
            match self.original_position(&part[..end]) {
                Some(position) => mapped.push_str(&(position + &part[end..])),
                None => mapped.push_str(&format!("{}{part}", self.origin)),
            }
        }
        mapped
    }

    /// Where `a.mjs:1:2` comes from.
    fn original_position(&self, position: &str) -> Option<String> {
        let (rest, column) = position.rsplit_once(':')?;
        let (path, line) = rest.rsplit_once(':')?;
        let (line, column): (u32, u32) = (line.parse().ok()?, column.parse().ok()?);
        let mut maps = self.maps.lock().unwrap_or_else(PoisonError::into_inner);
        let map = maps.entry(path.into()).or_insert_with(|| {
            let json = fs::read_to_string(self.bundle.join(format!("{path}.map"))).ok()?;
            SourceMap::from_json(serde_json::from_str(&json).ok()?).ok()
        });
        let map = map.as_ref()?;
        let table = map.generate_lookup_table();
        let token =
            map.lookup_source_view_token(&table, line.checked_sub(1)?, column.checked_sub(1)?)?;
        let source = token.get_source()?;
        Some(format!("{source}:{}:{}", token.get_src_line() + 1, token.get_src_col() + 1))
    }
}

fn encode_url_path(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(char::from(byte));
            }
            byte => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// Loads the test, passes on what it logs, and reports the first error, or `passed` once the module
/// has run.
fn page(bundle: &Path, entry: &str, is_photographed: bool) -> String {
    let stylesheet = format!("{entry}.css");
    let link = if bundle.join(&stylesheet).is_file() {
        let stylesheet_url = format!("/{}", encode_url_path(&stylesheet));
        format!("<link rel=\"stylesheet\" href=\"{stylesheet_url}\">\n")
    } else {
        String::new()
    };
    let module_url = format!("/{}", encode_url_path(&format!("{entry}.mjs")));
    let wait = if is_photographed { "<img src=\"/__finished\" hidden>\n" } else { "" };
    format!(
        r#"<!doctype html>
<meta charset="utf-8">
{link}<div id="root"></div>
{wait}<script type="module">
const {{ fetch }} = window;
const logError = console.error.bind(console);
let sent = Promise.resolve();
let reported = false;
const send = (path, body) => {{
  const request = sent.then(async () => {{
    const response = await fetch(path, {{ method: "POST", body }});
    if (!response.ok) throw new Error(`${{path}} returned ${{response.status}}`);
  }});
  sent = request.catch((error) => logError(`failed to send ${{path}}:`, error));
  return request;
}};
const show = (value) => {{
  if (typeof value === "string") return value;
  if (value instanceof Error) return value.stack;
  try {{
    return JSON.stringify(value) ?? String(value);
  }} catch {{
    return String(value);
  }}
}};
for (const level of ["debug", "error", "info", "log", "warn"]) {{
  const original = console[level];
  console[level] = (...values) => {{
    original.apply(console, values);
    send("/__console", `[${{level}}] ${{values.map(show).join(" ")}}`);
  }};
}}
const report = (status, error) => {{
  if (reported) return;
  reported = true;
  const payload = status === "passed"
    ? {{ status }}
    : {{ status, error: String(error?.stack ?? show(error)) }};
  send("/__result", JSON.stringify(payload));
}};
addEventListener("error", (event) => report("failed", event.error ?? event.message));
addEventListener("unhandledrejection", (event) => report("failed", event.reason));
await import("{module_url}").then(async () => {{
  // Rejections that nothing handles are reported in a later task.
  await new Promise((resolve) => setTimeout(resolve));
  report("passed");
}}, (error) => report("failed", error));
</script>
"#
    )
}

/// A headless browser with a throwaway profile, which must outlive the command.
fn browser(args: &TestOptions) -> Result<(Command, TempDir)> {
    let program = args.browser.clone().or_else(|| env::var("ROLLDOWN_BROWSER").ok());
    let profile = tempfile::tempdir()?;
    let mut command = Command::new(program.unwrap_or_else(|| "google-chrome".into()));
    command
        .env("HOME", profile.path())
        .args(["--headless=new", "--no-sandbox", "--no-first-run", "--window-size=1280,720"])
        .arg(format!("--user-data-dir={}", profile.path().display()))
        .stderr(Stdio::null())
        .stdout(Stdio::null());
    Ok((command, profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(env: Environment, entries: Vec<String>) -> TestOptions {
        TestOptions {
            entries,
            env,
            node: "node-must-not-run".into(),
            dom: None,
            browser: Some("false".into()),
            screenshot: false,
        }
    }

    #[test]
    fn site_finish_unblocks_waiting_request() {
        // Arrange: a site whose result has not arrived yet.
        let (sender, _results) = mpsc::channel();
        let site = Arc::new(Site {
            bundle: PathBuf::new(),
            origin: String::new(),
            page: String::new(),
            result: Mutex::new(sender),
            is_finished: Mutex::new(false),
            finished: Condvar::new(),
            maps: Mutex::default(),
        });
        let waiter = Arc::clone(&site);
        let handle = thread::spawn(move || waiter.respond("__finished", ""));

        // Act: finish the site without sending a result.
        site.finish();

        // Assert: the waiting handler returns immediately.
        assert_eq!(handle.join().unwrap(), None);
    }

    #[test]
    fn run_all_stops_when_cancelled() {
        // Arrange: two entries on a run that is already cancelled.
        let options = options(Environment::Node, vec!["first".into(), "second".into()]);
        let run =
            Run { bundle: Path::new("."), options: &options, is_cancelled: &AtomicBool::new(true) };

        // Act: run all entries.
        let result = run_all(&run);

        // Assert: no entry was launched.
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn run_in_browser_exits_on_browser_crash() {
        // Arrange: a browser command that exits right away with screenshots enabled.
        let bundle = tempfile::tempdir().unwrap();
        let mut options = options(Environment::Browser, vec!["a.test".into()]);
        options.screenshot = true;
        let run =
            Run { bundle: bundle.path(), options: &options, is_cancelled: &AtomicBool::new(false) };

        // Act: run the test.
        let error = run_in_browser(&run, "a.test").unwrap_err().to_string();

        // Assert: it fails immediately instead of waiting for the timeout.
        assert!(error.contains("browser exited"), "{error}");
    }

    #[test]
    fn original_position_zero_offset_returns_none() {
        // Arrange: a site with a valid empty source map.
        let bundle = tempfile::tempdir().unwrap();
        fs::write(
            bundle.path().join("a.mjs.map"),
            r#"{"version":3,"sources":["a.ts"],"names":[],"mappings":""}"#,
        )
        .unwrap();
        let (sender, _results) = mpsc::channel();
        let site = Site {
            bundle: bundle.path().into(),
            origin: String::new(),
            page: String::new(),
            result: Mutex::new(sender),
            is_finished: Mutex::new(false),
            finished: Condvar::new(),
            maps: Mutex::default(),
        };

        // Act: look up a zero line and column.
        let result = site.original_position("a.mjs:0:0");

        // Assert: it returns None instead of panicking on underflow.
        assert_eq!(result, None);
    }

    #[test]
    fn wait_kills_and_reaps_on_timeout_and_cancel() {
        // Arrange: two sleeping children, one hitting timeout and one already cancelled.
        let opts = options(Environment::Browser, vec![]);
        let active =
            Run { bundle: Path::new("."), options: &opts, is_cancelled: &AtomicBool::new(false) };
        let cancelled =
            Run { bundle: Path::new("."), options: &opts, is_cancelled: &AtomicBool::new(true) };
        let mut timed_out = BrowserChild(Command::new("sleep").arg("60").spawn().unwrap());
        let mut aborted = BrowserChild(Command::new("sleep").arg("60").spawn().unwrap());

        // Act: wait on both.
        let timeout_err =
            wait(&active, &mut timed_out.0, Duration::from_millis(20)).unwrap_err().to_string();
        let cancel_err =
            wait(&cancelled, &mut aborted.0, Duration::from_secs(5)).unwrap_err().to_string();
        let timed_out_pid = timed_out.0.id();
        let aborted_pid = aborted.0.id();
        drop(timed_out);
        drop(aborted);

        // Assert: both fail with their reason and leave no running process behind.
        assert!(timeout_err.contains("did not exit"), "{timeout_err}");
        assert!(cancel_err.contains("cancelled"), "{cancel_err}");
        assert!(!Path::new(&format!("/proc/{timed_out_pid}")).exists());
        assert!(!Path::new(&format!("/proc/{aborted_pid}")).exists());
    }

    #[test]
    fn page_percent_encodes_entry_url_special_chars() {
        // Arrange: a bundle containing a stylesheet and entry whose name has `#`, `?`, `%`, and space.
        let temp = tempfile::tempdir().unwrap();
        let entry = "a#b?c%d e";
        fs::write(temp.path().join(format!("{entry}.css")), "").unwrap();

        // Act: render the browser test page HTML.
        let html = page(temp.path(), entry, false);

        // Assert: both stylesheet href and dynamic import URL percent-encode reserved characters.
        assert!(html.contains("href=\"/a%23b%3Fc%25d%20e.css\""), "{html}");
        assert!(html.contains("await import(\"/a%23b%3Fc%25d%20e.mjs\")"), "{html}");
    }

    #[test]
    fn site_respond_rejects_paths_outside_bundle() {
        // Arrange: a bundle directory with an asset inside, a secret beside it, and an escape symlink.
        let temp = tempfile::tempdir().unwrap();
        let bundle = temp.path().join("bundle");
        fs::create_dir_all(bundle.join("nested")).unwrap();
        fs::write(bundle.join("nested/ok.txt"), "ok").unwrap();
        fs::write(temp.path().join("secret.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(temp.path().join("secret.txt"), bundle.join("escape.txt"))
            .unwrap();
        let (sender, _receiver) = mpsc::channel();
        let site = Site {
            bundle,
            origin: "http://127.0.0.1:0/".into(),
            page: String::new(),
            result: Mutex::new(sender),
            is_finished: Mutex::new(false),
            finished: Condvar::new(),
            maps: Mutex::default(),
        };
        let blocked = [
            "../secret.txt",
            "nested/../../secret.txt",
            "/etc/passwd",
            "//etc/passwd",
            "nested\\..\\..\\secret.txt",
            "nested/ok.txt\0.js",
            "escape.txt",
        ];

        // Act: request each blocked path and the valid nested asset.
        let denied: Vec<_> = blocked.iter().map(|path| site.respond(path, "")).collect();
        let allowed = site.respond("nested/ok.txt", "");

        // Assert: only the confined asset is served.
        assert!(denied.iter().all(Option::is_none), "{denied:?}");
        assert_eq!(allowed.as_deref(), Some(b"ok".as_slice()));
    }

    fn site(bundle: PathBuf) -> Site {
        let (sender, _results) = mpsc::channel();
        Site {
            bundle,
            origin: String::new(),
            page: String::new(),
            result: Mutex::new(sender),
            is_finished: Mutex::new(false),
            finished: Condvar::new(),
            maps: Mutex::default(),
        }
    }

    #[test]
    fn parse_result_passed_returns_passed() {
        // Arrange: a site and a structured passing payload.
        let site = site(PathBuf::new());

        // Act: parse the payload.
        let result = site.parse_result(r#"{"status":"passed"}"#);

        // Assert: it reports Passed.
        assert_eq!(result, BrowserResult::Passed);
    }

    #[test]
    fn parse_result_failed_ok_returns_failed() {
        // Arrange: a site and a failure payload whose error text is "ok".
        let site = site(PathBuf::new());

        // Act: parse the payload.
        let result = site.parse_result(r#"{"status":"failed","error":"ok"}"#);

        // Assert: it reports Failed instead of false-passing on "ok".
        assert_eq!(result, BrowserResult::Failed { error: "ok".into() });
    }

    #[test]
    fn parse_result_invalid_payload_returns_failed() {
        // Arrange: a site and a bare "ok" string without a discriminant.
        let site = site(PathBuf::new());

        // Act: parse the payload.
        let result = site.parse_result("ok");

        // Assert: it fails explicitly with an invalid-result error.
        match result {
            BrowserResult::Failed { error } => {
                assert!(error.contains("invalid browser result"), "{error}");
            }
            BrowserResult::Passed => panic!("bare string must not pass"),
        }
    }
}
