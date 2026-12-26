//! A small local HTTP server for the dev server and browser tests.

use crate::manifest::extension;
use anyhow::Result;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

pub struct Request {
    pub path: String,
    pub body: String,
}

/// Answers requests one at a time; `None` becomes a 404.
pub fn serve(
    listener: &TcpListener,
    mut respond: impl FnMut(&Request) -> Option<Vec<u8>>,
) -> Result<()> {
    for stream in listener.incoming() {
        // Browsers drop connections freely, so a failed exchange is not an error.
        let _ = answer(stream?, &mut respond);
    }
    Ok(())
}

fn answer(
    mut stream: TcpStream,
    respond: &mut impl FnMut(&Request) -> Option<Vec<u8>>,
) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split('?').next().unwrap_or("/").trim_start_matches('/').to_string();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse()?;
        }
    }
    let mut body = String::new();
    reader.take(length).read_to_string(&mut body)?;
    let request = Request { path, body };
    let (status, content) = match respond(&request) {
        Some(content) => ("200 OK", content),
        None => ("404 Not Found", b"not found\n".to_vec()),
    };
    let mime = match extension(&request.path) {
        "mjs" | "js" | "cjs" => "text/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "" | "html" => "text/html",
        _ => "application/octet-stream",
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        content.len()
    )?;
    stream.write_all(&content)?;
    Ok(())
}
