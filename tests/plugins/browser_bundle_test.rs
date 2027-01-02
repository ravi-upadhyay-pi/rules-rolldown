//! Checks which runner serves a bundle whose library was compiled with a custom plugin.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

fn command(name: &str) -> String {
    let value = env::var(name).unwrap();
    if value.ends_with(".cmd") { fs::read_to_string(value).unwrap() } else { value }
}

/// The program that the command in the variable `name` starts.
fn program(name: &str) -> String {
    command(name).split(' ').next().unwrap().to_string()
}

#[test]
fn servers_use_custom_runner_only_for_sources() {
    // Arrange: both runners.
    let [stock, custom] = ["STOCK_RUNNER", "CUSTOM_RUNNER"].map(program);

    // Act: look at the programs of the servers.
    let servers = ["DEV", "STOCK_DEV", "DEV_WATCH"].map(program);

    // Assert: only the one that compiles the library again needs its plugin.
    assert_ne!(stock, custom);
    assert_eq!(servers, [stock.clone(), stock, custom]);
}

#[test]
fn servers_serve_code_that_the_plugin_made() {
    // Arrange: JSX that only the plugin's options turn into calls of `h`.
    let expected = "h(\"b\", null, \"typed\")";

    // Act: load the code from both servers.
    let scripts = ["DEV", "DEV_WATCH"].map(|name| {
        let command = command(name);
        let mut words = command.split(' ');
        let mut server = Command::new(words.next().unwrap())
            .args(words)
            .args(["--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(server.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let address = line.trim().trim_end_matches('/').rsplit("http://").next().unwrap();
        let mut stream = TcpStream::connect(address).unwrap();
        write!(stream, "GET /browser_bundle.mjs HTTP/1.1\r\n\r\n").unwrap();
        let mut script = String::new();
        stream.read_to_string(&mut script).unwrap();
        server.kill().unwrap();
        server.wait().unwrap();
        script
    });

    // Assert: compiled ahead of time or not, it is the same.
    for script in scripts {
        assert!(script.contains(expected), "{script}");
    }
}
