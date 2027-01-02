//! Links a bundle again after every change, for the dev server and for tests.

use crate::engine::{Engine, Event};
use crate::link::{expand, static_files};
use crate::manifest::Bundle;
use crate::spec::read_bundle_spec;
use crate::plugin::Registry;
use anyhow::Result;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_STARTUP_RESTARTS: usize = 2;

/// What to do with the links of a bundle.
pub(crate) trait Watcher {
    /// Whether pages run edits without loading `bundle` again.
    fn is_hot(&self, bundle: &Bundle) -> bool;

    /// Called before the bundle is linked from the start, which drops what the last engine did.
    fn restart(&self);

    /// Takes the engine, whose links follow, or why there is none.
    fn start(&self, engine: Result<Engine>);

    /// Takes an event other than [`Event::Stale`].
    fn handle(&self, bundle: &Bundle, event: Event);
}

/// Links the bundle described by `spec` whenever something changes, forever.
///
/// The spec is watched too, because a build that regenerates a file may also move it.
pub(crate) fn watch(
    root: &Path,
    spec: &Path,
    registry: &Registry,
    mut bundle: Bundle,
    watcher: &impl Watcher,
) -> ! {
    let mut startup_restarts = 0;
    loop {
        watcher.restart();
        let (sender, events) = channel();
        // The engine misses edits before the first link is over, so those start it again.
        let latest = read_bundle_spec(spec).map(|latest| bundle = latest);
        let sources = modified(root, spec, &bundle, true);
        let engine = latest.and_then(|()| {
            Engine::start(root, &bundle, registry, watcher.is_hot(&bundle), move |event| {
                sender.send(event).ok();
            })
        });
        // Once it linked, the engine finds changes of sources itself. Until then it would try again with
        // what was compiled before.
        let mut needs_restart = engine.is_err();
        let mut has_linked = false;
        let inputs = modified(root, spec, &bundle, false);
        let engine_started = engine.is_ok();
        watcher.start(engine);
        let is_outdated = modified(root, spec, &bundle, true) != sources;
        if is_outdated && startup_restarts < MAX_STARTUP_RESTARTS {
            startup_restarts += 1;
            continue;
        }
        let mut wait_for_link = engine_started && is_outdated;
        let mut last_poll = Instant::now();
        loop {
            match events.recv_timeout(POLL_INTERVAL) {
                Ok(Event::Stale) => break,
                Ok(_) if needs_restart => {
                    if !wait_for_link && modified(root, spec, &bundle, true) != sources {
                        break;
                    }
                }
                Ok(event) => {
                    let is_linked = matches!(event, Event::Linked(_));
                    if let Event::Linked(linked) = &event {
                        wait_for_link = false;
                        has_linked |= linked.is_ok();
                        needs_restart = !has_linked;
                        startup_restarts = 0;
                    }
                    watcher.handle(&bundle, event);
                    if is_linked && is_outdated {
                        break;
                    }
                    if last_poll.elapsed() >= POLL_INTERVAL {
                        last_poll = Instant::now();
                        let known = if needs_restart { &sources } else { &inputs };
                        if !wait_for_link && modified(root, spec, &bundle, needs_restart) != *known
                        {
                            break;
                        }
                    }
                }
                Err(error) => {
                    last_poll = Instant::now();
                    let known = if needs_restart { &sources } else { &inputs };
                    let changed = modified(root, spec, &bundle, needs_restart) != *known;
                    let is_disconnected = error == RecvTimeoutError::Disconnected;
                    if should_restart_on_poll_error(
                        wait_for_link,
                        is_outdated,
                        changed,
                        is_disconnected,
                    ) {
                        break;
                    }
                    if is_disconnected {
                        thread::sleep(POLL_INTERVAL);
                    }
                }
            }
        }
    }
}

/// When each file that the bundle is made from changed. Files are identified by their real path, so
/// replacing a symlink counts as a change.
fn modified(
    root: &Path,
    spec: &Path,
    bundle: &Bundle,
    with_sources: bool,
) -> BTreeSet<(PathBuf, Option<SystemTime>)> {
    let libraries = bundle.libraries.iter();
    let plugins = libraries.clone().flat_map(|library| &library.plugins).chain(&bundle.plugins);
    let inputs = plugins.flat_map(|plugin| &plugin.inputs);
    let inputs = inputs.map(|input| (String::new(), root.join(input))).collect();
    let copied = [static_files(root, bundle), expand(inputs)];
    let copied = copied.into_iter().flatten().flatten().map(|(_, file)| file);
    let sources = libraries.filter(|_| with_sources).flat_map(|library| library.srcs.values());
    let manifests = bundle
        .packages
        .iter()
        .filter(|_| with_sources)
        .map(|package| Path::new(&package.directory).join("package.json"));
    let sources = sources.map(|file| root.join(file)).chain(manifests.map(|file| root.join(file)));
    let modified = |file: PathBuf| {
        let modified = fs::metadata(&file).and_then(|metadata| metadata.modified());
        (fs::canonicalize(&file).unwrap_or(file), modified.ok())
    };
    copied.chain(sources).chain([spec.to_path_buf()]).map(modified).collect()
}

fn should_restart_on_poll_error(
    wait_for_link: bool,
    is_outdated: bool,
    changed: bool,
    is_disconnected: bool,
) -> bool {
    if wait_for_link && !is_disconnected {
        return false;
    }
    is_outdated || changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_restart_on_poll_error_waits_for_link_until_disconnected() {
        // Arrange: startup-restart cap hit with an outdated source while the engine is linking.
        let cases = [
            (true, true, true, false, false),
            (true, true, true, true, true),
            (false, true, false, false, true),
            (false, false, true, false, true),
            (false, false, false, false, false),
        ];

        // Act: evaluate the poll-timeout restart guard for each state.
        let results: Vec<_> = cases
            .into_iter()
            .map(|(wait_for_link, is_outdated, changed, disconnected, expected)| {
                (
                    should_restart_on_poll_error(wait_for_link, is_outdated, changed, disconnected),
                    expected,
                )
            })
            .collect();

        // Assert: timeout waits for the first Linked event unless the engine disconnected.
        for (actual, expected) in results {
            assert_eq!(actual, expected);
        }
    }
}
