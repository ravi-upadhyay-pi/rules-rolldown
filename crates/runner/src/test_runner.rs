//! Runs linked test bundles in Node, in Node with a simulated DOM, or in a real browser.

use crate::serve::serve;
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, ValueEnum};
use std::env;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

#[derive(Args)]
pub struct TestArgs {
    /// Directory written by `bundle`.
    #[arg(long)]
    bundle: PathBuf,
    /// Entry names to run, in order.
    entries: Vec<String>,
    #[arg(long, value_enum)]
    env: Environment,
    #[arg(long, default_value = "node")]
    node: PathBuf,
    /// Module that installs a simulated DOM before the test.
    #[arg(long)]
    dom: Option<PathBuf>,
    /// Browser command; defaults to `$ROLLDOWN_BROWSER`, then `google-chrome`.
    #[arg(long)]
    browser: Option<String>,
    /// Saves a PNG of each page next to the test's other outputs.
    #[arg(long)]
    screenshot: bool,
}

#[derive(Clone, Copy, Eq, PartialEq, ValueEnum)]
enum Environment {
    Node,
    HappyDom,
    Browser,
}

const BROWSER_TIMEOUT: Duration = Duration::from_secs(60);

/// Imports the test named by the last argument and stays alive until it finishes.
///
/// React's `act` leaves message ports open, which would otherwise keep Node running forever.
const RUN_IN_NODE: &str = r#"
const { MessageChannel } = globalThis;
globalThis.MessageChannel = class extends MessageChannel {
  constructor() {
    super();
    setImmediate(() => { this.port1.unref(); this.port2.unref(); });
  }
};
const running = setInterval(() => {}, 1 << 30);
await import(process.argv.at(-1));
clearInterval(running);
"#;

/// Runs each entry; it passes when its module finishes loading without throwing.
pub fn test(args: &TestArgs) -> Result<()> {
    ensure!(
        args.env == Environment::Browser || !args.screenshot,
        "screenshots need `env = \"browser\"`"
    );
    args.entries.iter().try_for_each(|entry| match args.env {
        Environment::Browser => run_in_browser(args, entry),
        Environment::Node | Environment::HappyDom => run_in_node(args, entry),
    })
}

fn run_in_node(args: &TestArgs, entry: &str) -> Result<()> {
    let mut command = Command::new(&args.node);
    if let Some(dom) = &args.dom {
        let dom = fs::canonicalize(dom)?;
        command.arg("--import").arg(format!("file://{}", dom.display()));
    }
    let test = fs::canonicalize(args.bundle.join(format!("{entry}.mjs")))?;
    command.args(["--input-type=module", "--eval", RUN_IN_NODE]);
    command.arg(format!("file://{}", test.display()));
    let status = command.status();
    let status = status.with_context(|| format!("running {}", args.node.display()))?;
    ensure!(status.success(), "{entry} failed: {status}");
    Ok(())
}

fn run_in_browser(args: &TestArgs, entry: &str) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/", listener.local_addr()?);
    let (sender, results) = mpsc::channel();
    let bundle = args.bundle.clone();
    let page = page(&bundle, entry);
    thread::spawn(move || {
        serve(&listener, |request| match request.path.as_str() {
            "" => Some(page.clone().into_bytes()),
            "__result" => {
                let _ = sender.send(request.body.clone());
                Some(Vec::new())
            }
            path => fs::read(bundle.join(path)).ok(),
        })
    });
    let mut child = browser(args)?.0.arg(&url).spawn().context("starting the browser")?;
    let result = results.recv_timeout(BROWSER_TIMEOUT);
    child.kill()?;
    child.wait()?;
    match result.as_deref() {
        Ok("ok") => {}
        Ok(error) => bail!("{entry} failed in the browser:\n{error}"),
        Err(_) => bail!("{entry} did not finish within {BROWSER_TIMEOUT:?}"),
    }
    if args.screenshot {
        let directory =
            env::var_os("TEST_UNDECLARED_OUTPUTS_DIR").map_or_else(env::temp_dir, PathBuf::from);
        let image = directory.join(format!("{entry}.png"));
        let mut screenshot = browser(args)?;
        let command = screenshot.0.arg(format!("--screenshot={}", image.display())).arg(&url);
        ensure!(command.status()?.success() && image.is_file(), "no screenshot for {entry}");
        println!("screenshot: {}", image.display());
    }
    Ok(())
}

/// Loads the test and reports the first error, or `ok` once the module has run.
fn page(bundle: &Path, entry: &str) -> String {
    let stylesheet = format!("{entry}.css");
    let link = if bundle.join(&stylesheet).is_file() {
        format!("<link rel=\"stylesheet\" href=\"/{stylesheet}\">\n")
    } else {
        String::new()
    };
    format!(
        r#"<!doctype html>
<meta charset="utf-8">
{link}<div id="root"></div>
<script type="module">
const report = (result) => fetch("/__result", {{ method: "POST", body: String(result?.stack ?? result) }});
addEventListener("error", (event) => report(event.error ?? event.message));
addEventListener("unhandledrejection", (event) => report(event.reason));
import("/{entry}.mjs").then(() => report("ok"), report);
</script>
"#
    )
}

/// A headless browser with a throwaway profile, which must outlive the command.
fn browser(args: &TestArgs) -> Result<(Command, TempDir)> {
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
