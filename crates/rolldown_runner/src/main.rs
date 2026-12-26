fn main() -> anyhow::Result<()> {
    rolldown_runner::cli_main(rolldown_runner::PluginRegistry::new())
}
