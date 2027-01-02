//! Runs the servers that come with a bundle, as `weld run` does.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Server {
    process: Child,
    address: String,
    /// The printed URL after the address.
    base: String,
}

impl Server {
    /// Starts the command in the variable `name` on a free port.
    fn start(name: &str) -> Server {
        let command = fs::read_to_string(env::var(name).unwrap()).unwrap();
        let mut words = command.split(' ');
        let mut process = Command::new(words.next().unwrap())
            .args(words)
            .args(["--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let (address, base) = line.trim().split_once("http://").unwrap().1.split_once('/').unwrap();
        Server { process, address: address.into(), base: format!("/{base}") }
    }

    /// The whole response for `path` when a browser navigates there.
    fn open(&self, path: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nAccept: text/html\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
    }
}

#[test]
fn servers_serve_from_public_path() {
    // Arrange: both servers of a bundle whose files belong in `/absolute`.
    let servers = ["ABSOLUTE_DEV", "ABSOLUTE_DEV_WATCH"].map(Server::start);

    // Act: open the root, a directory, a client-side route, and a script.
    let paths = ["/", "/absolute/admin", "/absolute/users/7", "/absolute/js/app.js"];
    let opened = servers.each_ref().map(|server| paths.map(|path| server.open(path)));

    // Assert: each is found where the pages expect it.
    for (server, [root, directory, route, script]) in servers.iter().zip(opened) {
        assert_eq!(server.base, "/absolute/");
        assert!(root.contains("Location: /absolute/\r\n"), "{root}");
        assert!(directory.contains("Location: /absolute/admin/\r\n"), "{directory}");
        assert!(route.contains("<title>Shop</title>"), "{route}");
        assert!(script.starts_with("HTTP/1.1 200 "), "{script}");
    }
}

#[test]
fn servers_add_page_to_bundle_without_one() {
    // Arrange: both servers of a bundle that has two entries and no page.
    let servers = ["THEMED_DEV", "THEMED_DEV_WATCH"].map(Server::start);

    // Act: open the page.
    let pages = servers.each_ref().map(|server| server.open("/"));

    // Assert: it loads both, and only the watching server adds its client.
    for page in &pages {
        assert!(page.contains("/plain.mjs") && page.contains("/themed.mjs"), "{page}");
    }
    assert_eq!(pages.map(|page| page.contains("__events")), [false, true]);
}

#[test]
fn servers_stop_when_interrupted() {
    // Arrange: both servers, each with an open page that waits for events.
    let mut servers = ["THEMED_DEV", "THEMED_DEV_WATCH"].map(Server::start);
    let pages = servers.each_ref().map(|server| {
        let mut stream = TcpStream::connect(&server.address).unwrap();
        write!(stream, "GET /__events HTTP/1.1\r\n\r\n").unwrap();
        stream
    });

    // Act: press Ctrl-C.
    for server in &mut servers {
        let id = server.process.id().to_string();
        assert!(Command::new("kill").args(["-INT", &id]).status().unwrap().success());
        server.process.wait().unwrap();
    }

    // Assert: nothing listens any more, and the pages are disconnected.
    for (server, mut page) in servers.iter().zip(pages) {
        assert!(TcpStream::connect(&server.address).is_err());
        page.read_to_end(&mut Vec::new()).ok();
    }
}
