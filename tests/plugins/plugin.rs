//! Plugin for the tests in this package: runs programs at build time, and imports a package.

use anyhow::{Context as _, Result, ensure};
use rolldown_plugin_api::{HostContext, LibraryPlugin, Module, Registry};
use serde::Deserialize;
use std::path::Path;
use std::process::Command;

pub fn register(registry: &mut Registry) -> Result<()> {
    registry.library::<Evaluate>("evaluate")
}

/// Replaces `@node(…)` with what the code prints in Node.js, and `@upper(…)` with the output of the
/// `upper` tool. Compiled JSX calls `h`, which the plugin imports from its runtime package.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evaluate {}

impl LibraryPlugin for Evaluate {
    fn files(&self) -> Vec<String> {
        vec!["tests/plugins/*.tsx".into()]
    }

    fn transform(&self, ctx: &HostContext, module: &mut Module) -> Result<()> {
        let node = ctx.node().context("no Node.js")?;
        let upper = ctx.tool("upper").context("no tool `upper`")?;
        module.code = replace_calls(&module.code, "@node(", |code| run(node, &["-p", code]))?;
        module.code = replace_calls(&module.code, "@upper(", |text| run(upper, &[text]))?;
        module.code.insert_str(0, "import { h } from \"evaluate-runtime\"; ");
        Ok(())
    }
}

fn replace_calls(
    code: &str,
    start: &str,
    evaluate: impl Fn(&str) -> Result<String>,
) -> Result<String> {
    let mut parts = code.split(start);
    let mut replaced = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (argument, rest) = part.split_once(')').context("unclosed call")?;
        replaced.push_str(&format!("{:?}{rest}", evaluate(argument)?));
    }
    Ok(replaced)
}

fn run(program: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new(program).args(arguments).output();
    let output = output.with_context(|| format!("running {}", program.display()))?;
    ensure!(output.status.success(), "{} failed", program.display());
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}
