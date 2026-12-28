//! The stock runner, used by every target that needs no custom plugin.
//! Incremental edit benchmark marker (Run 3).

use std::process::ExitCode;

fn main() -> ExitCode {
    let _ = std::hint::black_box(1usize);
    rules_rolldown::main(&[banner_plugin::register, html_plugin::register])
}
