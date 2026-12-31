//! Local servers for a built bundle, and for one that is linked again after every change.

use crate::link::{expand, files, link, static_files};
use crate::manifest::{Bundle, read_json};
use crate::plugin::Registry;
use crate::serve::{Response, serve};
use crate::site::{Site, normalize_base};
use anyhow::{Context, Result};
use clap::Args;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const EVENTS: &str = "__events";
/// Reloads the page when `VERSION` is no longer the latest, and shows errors over it.
const CLIENT: &str = include_str!("dev.html");

#[derive(Args)]
pub struct Address {
    /// URL path of the directory that the bundle is served from.
    #[arg(long, default_value = "/", overrides_with = "base")]
    pub base: String,
    /// Address to listen on; `0.0.0.0` accepts connections from other machines.
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,
    #[arg(long, default_value_t = 4173)]
    pub port: u16,
}

impl Address {
    fn listen(&self, name: &str) -> Result<TcpListener> {
        let Address { base, host, port } = self;
        let base = normalize_base(base);
        let listener = TcpListener::bind((host.as_str(), *port))
            .with_context(|| format!("cannot listen on {host}:{port}"))?;
        println!("Serving {name} at http://{}{base}", listener.local_addr()?);
        Ok(listener)
    }
}

/// Serves the files in `directory` as they are now, until interrupted.
pub fn serve_directory(directory: &Path, address: &Address) -> Result<()> {
    let site = Site::read(directory, &address.base)?;
    let listener = address.listen(&directory.display().to_string())?;
    serve(&listener, |request| site.respond(request))
}

/// Serves the bundle described by `spec`, and links it again when a file changes, until interrupted.
///
/// The spec is one of the files, because a build that regenerates a file may also move it. A failed
/// link is shown on the page, and the last good files are served until the next one succeeds.
pub fn dev(root: &Path, spec: &Path, registry: &Registry, address: &Address) -> Result<()> {
    let bundle: Bundle = read_json(spec)?;
    let listener = address.listen(&bundle.label)?;
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_millis();
    let mut server = Server {
        root,
        spec,
        registry,
        started,
        bundle,
        modified: Modified::new(),
        site: Site { base: normalize_base(&address.base), ..Site::default() },
        builds: 0,
        error: None,
        pages: Vec::new(),
    };
    server.refresh();
    let server = Mutex::new(server);
    thread::scope(|scope| {
        scope.spawn(|| {
            loop {
                lock(&server).refresh();
                thread::sleep(POLL_INTERVAL);
            }
        });
        serve(&listener, |request| {
            let mut server = lock(&server);
            // A request right after an edit must not get old files.
            server.refresh();
            if request.path == EVENTS {
                let (sender, receiver) = channel();
                sender.send(server.state()).ok();
                server.pages.push(sender);
                return Response::Events(receiver);
            }
            match server.site.respond(request) {
                Response::Page(page) => Response::Page(server.with_client(&page)),
                // Without a first successful link there is no page to show the error on.
                Response::NotFound if request.accepts_html && server.error.is_some() => {
                    Response::Page(server.with_client(b"<!doctype html>\n"))
                }
                response => response,
            }
        })
    })
}

fn lock<'a, 'b>(server: &'a Mutex<Server<'b>>) -> MutexGuard<'a, Server<'b>> {
    server.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Server<'a> {
    root: &'a Path,
    spec: &'a Path,
    registry: &'a Registry,
    /// Tells pages of an earlier server apart, which reconnect to this one.
    started: u128,
    bundle: Bundle,
    modified: Modified,
    site: Site,
    /// Number of successful links.
    builds: usize,
    /// Why the latest link failed.
    error: Option<String>,
    /// Open pages.
    pages: Vec<Sender<String>>,
}

impl Server<'_> {
    /// Links again if a file changed, and tells every page.
    fn refresh(&mut self) {
        // Taken before the link, so that an edit during it counts as another change.
        let modified = modification_times(self.root, self.spec, &self.bundle);
        if modified == self.modified {
            return;
        }
        self.modified = modified;
        match self.link() {
            Ok(files) => {
                self.site.files = files;
                self.builds += 1;
                self.error = None;
            }
            Err(error) => {
                eprintln!("{error:#}");
                self.error = Some(format!("{error:#}"));
            }
        }
        let state = self.state();
        self.pages.retain(|page| page.send(state.clone()).is_ok());
    }

    fn link(&mut self) -> Result<BTreeMap<String, Vec<u8>>> {
        self.bundle = read_json(self.spec)?;
        let linked = link(self.root, &self.bundle, self.registry)?;
        files(self.root, &self.bundle, &linked.outputs)
    }

    fn version(&self) -> String {
        format!("{}-{}", self.started, self.builds)
    }

    fn state(&self) -> String {
        json!({ "version": self.version(), "error": self.error }).to_string()
    }

    /// Adds the client to the end of a page's body, where it cannot change how the page is parsed.
    fn with_client(&self, page: &[u8]) -> Vec<u8> {
        let end = page.to_ascii_lowercase().windows(7).rposition(|tag| tag == b"</body>");
        let (before, after) = page.split_at(end.unwrap_or(page.len()));
        [before, CLIENT.replace("VERSION", &self.version()).as_bytes(), after].concat()
    }
}

/// Files are identified by their real path, so replacing a symlink counts as a change.
type Modified = BTreeSet<(PathBuf, Option<SystemTime>)>;

fn modification_times(root: &Path, spec: &Path, bundle: &Bundle) -> Modified {
    let sources = bundle.libraries.iter().flat_map(|library| library.srcs.values());
    let library_plugins = bundle.libraries.iter().flat_map(|library| &library.plugins);
    let inputs = library_plugins.chain(&bundle.plugins).flat_map(|plugin| &plugin.inputs);
    let inputs = inputs.map(|input| (String::new(), root.join(input))).collect();
    let copied = [static_files(root, bundle), expand(inputs)].into_iter().flatten().flatten();
    sources
        .map(|file| root.join(file))
        .chain(copied.map(|(_, file)| file))
        .chain([spec.to_path_buf()])
        .map(|file| {
            let modified = fs::metadata(&file).and_then(|metadata| metadata.modified());
            (fs::canonicalize(&file).unwrap_or(file), modified.ok())
        })
        .collect()
}
