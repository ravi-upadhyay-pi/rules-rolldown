// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

fn main() -> anyhow::Result<()> {
    rolldown_runner::cli_main(rolldown_runner::PluginRegistry::new())
}
