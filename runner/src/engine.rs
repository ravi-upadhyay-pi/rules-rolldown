//! Keeps a bundle linked while its sources change, doing only the work that an edit needs.

use crate::link::{Host, Linked, Prepared, prepare};
use crate::manifest::Bundle;
use crate::plugin::Registry;
use anyhow::Result;
use rolldown::{DevModeOptions, ExperimentalOptions};
use rolldown_common::{ClientHmrUpdate, Output};
use rolldown_dev::{BundlerConfig, DevEngine, DevOptions, DevWatchOptions, RebuildStrategy};
use std::path::Path;
use std::sync::Arc;
use tokio::runtime::Runtime;

/// Runs in the bundle, and applies edits to the modules on a page.
const HOT_RUNTIME: &str = include_str!("hmr.js");
/// Milliseconds between looks at the watched files. Looking also finds files that an editor
/// replaces, and works on network drives.
const POLL_INTERVAL: u64 = 50;

pub(crate) enum Event {
    /// What each page needs to run after an edit. The bundle itself follows as [`Event::Linked`].
    Edited(Vec<ClientHmrUpdate>),
    /// Files that an edit needs before the bundle is linked again.
    Added(Vec<Output>),
    Linked(Result<Linked>),
    /// Rolldown can only start over, because something else than code changed.
    Stale,
}

/// Links again after edits until it is dropped.
pub(crate) struct Engine {
    runtime: Runtime,
    engine: DevEngine,
}

impl Engine {
    /// Links `bundle`, and then again whenever a source changes, calling `report` each time.
    ///
    /// With `is_hot`, code contains what [`Event::Edited`] needs. Fails if the sources do not compile.
    pub fn start(
        root: &Path,
        bundle: &Bundle,
        registry: &Registry,
        is_hot: bool,
        report: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Engine> {
        let Prepared { host, mut options, plugins } = prepare(root, bundle, registry)?;
        options.experimental = Some(ExperimentalOptions {
            incremental_build: Some(true),
            dev_mode: is_hot.then(|| DevModeOptions {
                implement: Some(HOT_RUNTIME.into()),
                ..Default::default()
            }),
            ..options.experimental.unwrap_or_default()
        });
        let report = Arc::new(report);
        let [edited, added, linked] = [(); 3].map(|()| Arc::clone(&report));
        let (edited_host, linked_host) = (Arc::clone(&host), Arc::clone(&host));
        let dev_options = DevOptions {
            on_hmr_updates: Some(Arc::new(move |result| {
                // Linking fails for the same reason right after, and reports it.
                if let Ok((updates, _)) = result
                    && !edited_host.is_stale()
                {
                    edited(Event::Edited(updates));
                }
            })),
            on_additional_assets: Some(Arc::new(move |output| added(Event::Added(output.assets)))),
            on_output: Some(Arc::new(move |result| {
                linked(finish(&linked_host, result));
            })),
            rebuild_strategy: Some(RebuildStrategy::Always),
            watch: Some(DevWatchOptions {
                skip_write: Some(true),
                use_polling: Some(std::env::var_os("ROLLDOWN_WATCH_POLLING").is_some()),
                poll_interval: Some(POLL_INTERVAL),
                ..Default::default()
            }),
        };
        let runtime = Runtime::new()?;
        let describe = |errors: rolldown_error::BatchedBuildDiagnostic| host.describe(&errors);
        let engine = runtime.block_on(async {
            let engine = DevEngine::new(BundlerConfig::new(options, plugins), dev_options)?;
            engine.run().await?;
            Ok(engine)
        });
        Ok(Engine { runtime, engine: engine.map_err(describe)? })
    }

    /// Starts to include the page `id` in [`Event::Edited`].
    pub fn add_page(&self, id: &str) {
        self.runtime.block_on(self.engine.register_client(id.into()));
    }

    pub fn remove_page(&self, id: &str) {
        self.runtime.block_on(self.engine.remove_client(id));
    }

    /// Records that a page got the code of an edit, which later edits then leave out.
    pub fn delivered(&self, file: &str) {
        self.runtime.block_on(self.engine.notify_payload_delivered(file));
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.runtime.block_on(self.engine.close()).ok();
    }
}

fn finish(
    host: &Host,
    result: Result<rolldown_dev::BundleOutput, rolldown_error::BatchedBuildDiagnostic>,
) -> Event {
    if host.is_stale() {
        return Event::Stale;
    }
    Event::Linked(match result {
        Ok(output) => host.finish(output.assets, output.warnings),
        Err(errors) => Err(host.describe(&errors)),
    })
}
