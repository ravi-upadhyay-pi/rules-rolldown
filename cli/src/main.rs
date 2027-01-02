//! The stock runner, used by every target without custom plugins.

use std::process::ExitCode;

fn main() -> ExitCode {
    rules_rolldown::main(&[banner_plugin::register, html_plugin::register])
}
