//! A small local HTTP server for the dev server and browser tests.

use crate::manifest::extension;
use anyhow::Result;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, PoisonError};
use std::thread;

pub struct Request {
    pub path: String,
    pub body: String,
}

/// Calls `respond` for one request at a time; `None` becomes a 404.
pub fn serve(
    listener: &TcpListener,
    respond: impl FnMut(&Request) -> Option<Vec<u8>> + Send,
) -> Result<()> {
    let respond = Mutex::new(respond);
    thread::scope(|scope| {
        for stream in listener.incoming() {
            let stream = stream?;
            // Browsers open spare connections and drop others, so each gets a thread and a failed
            // exchange is not an error.
            scope.spawn(|| answer(stream, &respond));
        }
        Ok(())
    })
}

fn answer(
    mut stream: TcpStream,
    respond: &Mutex<impl FnMut(&Request) -> Option<Vec<u8>>>,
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
    let (status, content) = match respond.lock().unwrap_or_else(PoisonError::into_inner)(&request) {
        Some(content) => ("200 OK", content),
        None => ("404 Not Found", b"not found\n".to_vec()),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        content_type(&request.path),
        content.len()
    )?;
    stream.write_all(&content)?;
    Ok(())
}

/// Only text has a charset; browsers reject streamed WebAssembly whose type has any parameter.
fn content_type(path: &str) -> &'static str {
    match extension(path) {
        "" | "html" => "text/html; charset=utf-8",
        "mjs" | "js" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml; charset=utf-8",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}
