fn main() {
    let args = std::env::args().skip(1);
    if let Err(err) = rolldown_runner::run_cli_with_plugins(args, Vec::new()) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
