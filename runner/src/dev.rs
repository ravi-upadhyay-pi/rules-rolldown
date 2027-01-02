//! Local servers for a built bundle, and for one that is linked again after every change.

use crate::engine::{Engine, Event};
use crate::link::static_files;
use crate::manifest::{Bundle, Format};
use crate::spec::{dev_base, read_bundle_spec};
use crate::plugin::Registry;
use crate::serve::{Request, Response, serve};
use crate::site::{Entry, Site, normalize_base};
use crate::watch::{Watcher, watch};
use anyhow::{Context, Error, Result, ensure};
use clap::Args;
use rolldown_common::{ClientHmrUpdate, HmrUpdate, Output};
use serde_json::json;
use std::collections::BTreeMap;
use std::mem;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::SystemTime;

const EVENTS: &str = "__events";
/// Brings the page from `VERSION` to the latest one, by reloading it if need be, and shows errors.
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
    serve(&listener, &AtomicBool::new(false), |request| site.respond(request))
}

/// Serves the bundle described by `spec` until interrupted, and links it again when a file changes.
///
/// Edits of code run in open pages where modules accept them, and otherwise reload the pages. The spec
/// is watched too, because a build that regenerates a file may also move it. A failed link is shown on
/// the page, and the last good files are served until the next one succeeds.
pub fn dev(root: &Path, spec: &Path, registry: &Registry, address: &Address) -> Result<()> {
    let bundle = read_bundle_spec(spec)?;
    let base = if address.base == "/" { dev_base(&bundle) } else { address.base.clone() };
    let address = Address { base: base.clone(), host: address.host.clone(), port: address.port };
    let listener = address.listen(&bundle.label)?;
    serve_dev(root, spec, registry, listener, bundle, &base)
}

/// Serves the bundle on an already-bound `listener`, avoiding ephemeral port races.
pub fn dev_with_listener(
    root: &Path,
    spec: &Path,
    registry: &Registry,
    listener: TcpListener,
    base: &str,
) -> Result<()> {
    let bundle = read_bundle_spec(spec)?;
    serve_dev(root, spec, registry, listener, bundle, base)
}

fn serve_dev(
    root: &Path,
    spec: &Path,
    registry: &Registry,
    listener: TcpListener,
    bundle: Bundle,
    base: &str,
) -> Result<()> {
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_millis();
    let state = State {
        started,
        engine: None,
        site: Site { base: normalize_base(base), ..Site::default() },
        styles: Files::new(),
        builds: 0,
        error: None,
        is_ready: false,
        restarted: false,
        has_dynamic_styles: false,
        pages: BTreeMap::new(),
        edited: BTreeMap::new(),
    };
    let server = Server { root: root.into(), state: Mutex::new(state), ready: Condvar::new() };
    thread::scope(|scope| {
        scope.spawn(|| watch(root, spec, registry, bundle, &server));
        serve(&listener, &AtomicBool::new(false), |request| server.respond(request))
    })
}

/// Output path to content or disk path.
type Files = BTreeMap<String, Entry>;

struct Server {
    root: PathBuf,
    state: Mutex<State>,
    /// Signals [`State::is_ready`].
    ready: Condvar,
}

struct State {
    /// Tells pages of an earlier server apart, which reconnect to this one.
    started: u128,
    /// `None` if the sources did not compile when it was started last.
    engine: Option<Engine>,
    /// Files stay until the engine starts over, as open pages may still load them.
    site: Site,
    /// The latest stylesheets.
    styles: Files,
    /// Number of successful links.
    builds: usize,
    /// Why the latest link failed.
    error: Option<String>,
    /// Whether the first link since the engine started is over.
    is_ready: bool,
    /// Whether the next successful link replaces files from the previous engine.
    restarted: bool,
    /// Whether the last link has lazy stylesheets, which HMR patches do not wrap with `__loadStyles`.
    has_dynamic_styles: bool,
    /// Open pages by their ids.
    pages: BTreeMap<String, Sender<String>>,
    /// Pages that got the latest edit, and whether it was a JS patch.
    edited: BTreeMap<String, bool>,
}

impl Server {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn respond(&self, request: &Request) -> Response {
        let state = self.ready.wait_while(self.state(), |state| !state.is_ready);
        let mut state = state.unwrap_or_else(PoisonError::into_inner);
        if request.path == EVENTS {
            return state.connect(request.query.trim_start_matches('?'));
        }
        match state.site.respond(request) {
            Response::Page(page) => Response::Page(state.with_client(&page)),
            // Without a first successful link there is no page to show the error on.
            Response::NotFound if request.accepts_html && state.error.is_some() => {
                Response::Page(state.with_client(b"<!doctype html>\n"))
            }
            response => {
                if let Some(engine) = &state.engine {
                    engine.delivered(request.path.rsplit('/').next().unwrap_or_default());
                }
                response
            }
        }
    }
}

impl Watcher for Server {
    fn is_hot(&self, bundle: &Bundle) -> bool {
        bundle.format == Format::Esm
    }

    fn restart(&self) {
        let mut state = self.state();
        state.is_ready = false;
        state.restarted = true;
        state.has_dynamic_styles = false;
        state.engine = None;
        state.edited.clear();
    }

    fn start(&self, engine: Result<Engine>) {
        let mut state = self.state();
        match engine {
            Ok(engine) => state.engine = Some(engine),
            Err(error) => state.fail(&error),
        }
        self.ready.notify_all();
    }

    fn handle(&self, bundle: &Bundle, event: Event) {
        let mut state = self.state();
        match event {
            Event::Edited(updates) => state.edit(updates),
            Event::Added(outputs) => state.add(&outputs),
            Event::Linked(linked) => {
                match linked.and_then(|linked| {
                    let mut entries: Files = linked
                        .outputs
                        .iter()
                        .map(|o| (o.filename().to_string(), Entry::Bytes(o.content_as_bytes().to_vec())))
                        .collect();
                    for (path, file) in static_files(&self.root, bundle)? {
                        ensure!(
                            entries.insert(path.clone(), Entry::File(file)).is_none(),
                            "{}: static file {path} replaces an output",
                            bundle.label
                        );
                    }
                    Ok((entries, linked.has_dynamic_styles))
                }) {
                    Ok((files, has_dynamic_styles)) => state.update(files, has_dynamic_styles),
                    Err(error) => state.fail(&error),
                }
            }
            Event::Stale => {}
        }
        self.ready.notify_all();
    }
}

impl State {
    /// Sends the code of an edit to the pages that need it.
    fn edit(&mut self, updates: Vec<ClientHmrUpdate>) {
        self.edited.clear();
        for ClientHmrUpdate { client_id: page, update } in updates {
            match update {
                HmrUpdate::Patch(patch) if !self.has_dynamic_styles => {
                    let url = format!("{}{}", self.site.base, patch.filename);
                    self.site.files.insert(patch.filename, Entry::Bytes(patch.code.into_bytes()));
                    if let (Some(file), Some(map)) = (patch.sourcemap_filename, patch.sourcemap) {
                        self.site.files.insert(file, Entry::Bytes(map.into_bytes()));
                    }
                    let edit = json!({ "edit": { "url": url, "changed": patch.changed_ids } });
                    self.pages.get(&page).map(|sender| sender.send(edit.to_string()));
                    self.edited.insert(page, true);
                }
                HmrUpdate::Noop => {
                    self.edited.insert(page, false);
                }
                HmrUpdate::Patch(_) | HmrUpdate::FullReload { .. } => {}
            }
        }
    }

    fn add(&mut self, outputs: &[Output]) {
        self.site.files.extend(
            outputs.iter().map(|output| {
                (output.filename().to_string(), Entry::Bytes(output.content_as_bytes().to_vec()))
            }),
        );
    }

    /// Serves the files of a new link.
    fn update(&mut self, files: Files, has_dynamic_styles: bool) {
        let styles = files.iter().filter(|(path, _)| path.ends_with(".css"));
        let styles: Files = styles.map(|(path, code)| (path.clone(), code.clone())).collect();
        // Pages know the stylesheets by their paths.
        let has_same_paths = styles.keys().eq(self.styles.keys());
        let has_new_styles = styles != self.styles;
        let edited = mem::take(&mut self.edited);
        self.styles = styles;
        self.has_dynamic_styles = has_dynamic_styles;
        if mem::take(&mut self.restarted) {
            self.site.files = files;
        } else {
            self.site.files.extend(files);
        }
        self.builds += 1;
        self.error = None;
        self.is_ready = true;
        self.tell_pages(has_new_styles, |page| {
            has_same_paths
                && edited.get(page).is_some_and(|is_patch| !is_patch || !has_dynamic_styles)
        });
    }

    fn fail(&mut self, error: &Error) {
        let error = format!("{error:#}");
        eprintln!("{error}");
        self.error = Some(error);
        self.is_ready = true;
        self.tell_pages(false, |_| false);
    }

    /// Tells every page the state. Those for which `is_hot` need not reload for it.
    fn tell_pages(&mut self, has_new_styles: bool, is_hot: impl Fn(&str) -> bool) {
        let (version, error, engine) = (self.version(), &self.error, &self.engine);
        self.pages.retain(|page, sender| {
            let is_open =
                sender.send(message(&version, error, is_hot(page), has_new_styles)).is_ok();
            if let Some(engine) = engine
                && !is_open
            {
                engine.remove_page(page);
            }
            is_open
        });
    }

    fn connect(&mut self, page: &str) -> Response {
        let (sender, receiver) = channel();
        sender.send(message(&self.version(), &self.error, false, false)).ok();
        self.pages.insert(page.into(), sender);
        if let Some(engine) = &self.engine {
            engine.add_page(page);
        }
        Response::Events(receiver)
    }

    fn version(&self) -> String {
        format!("{}-{}", self.started, self.builds)
    }

    /// Adds the client to the end of a page's body, where it cannot change how the page is parsed.
    fn with_client(&self, page: &[u8]) -> Vec<u8> {
        let end = page.to_ascii_lowercase().windows(7).rposition(|tag| tag == b"</body>");
        let (before, after) = page.split_at(end.unwrap_or(page.len()));
        [before, CLIENT.replace("VERSION", &self.version()).as_bytes(), after].concat()
    }
}

fn message(version: &str, error: &Option<String>, is_hot: bool, has_new_styles: bool) -> String {
    json!({ "version": version, "error": error, "isHot": is_hot, "hasNewStyles": has_new_styles })
        .to_string()
}
