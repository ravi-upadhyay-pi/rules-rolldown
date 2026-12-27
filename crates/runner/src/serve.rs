//! A small local HTTP server for the dev server and browser tests.

use crate::manifest::extension;
use anyhow::Result;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::ops::Range;
use std::sync::{Mutex, PoisonError};
use std::thread;

pub struct Request {
    /// Decoded path without the leading slash or query.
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
    let mut words = line.split_whitespace();
    let is_head = words.next() == Some("HEAD");
    let path = words.next().unwrap_or("/").split('?').next().unwrap_or("/");
    let path = percent_decode(path.trim_start_matches('/'));
    let mut length = 0;
    let mut range = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        let (name, value) = header.split_once(':').unwrap_or_default();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse()?,
            "range" => range = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let mut body = String::new();
    reader.take(length).read_to_string(&mut body)?;
    let request = Request { path, body };
    let (mut status, content) =
        match respond.lock().unwrap_or_else(PoisonError::into_inner)(&request) {
            Some(content) => ("200 OK", content),
            None => ("404 Not Found", b"not found\n".to_vec()),
        };
    let mut body = content.as_slice();
    let mut content_range = String::new();
    // Media players ask for parts of a file, and only allow seeking if they get them.
    if status == "200 OK"
        && let Some(range) = range.as_deref().and_then(|range| parse_range(range, content.len()))
    {
        if range.is_empty() {
            status = "416 Range Not Satisfiable";
            content_range = format!("Content-Range: bytes */{}\r\n", content.len());
        } else {
            status = "206 Partial Content";
            content_range = format!(
                "Content-Range: bytes {}-{}/{}\r\n",
                range.start,
                range.end - 1,
                content.len()
            );
        }
        body = &content[range];
    }
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{content_range}Accept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        content_type(&request.path),
        body.len()
    )?;
    if !is_head {
        stream.write_all(body)?;
    }
    Ok(())
}

/// Reads `bytes=1-5`, `bytes=1-`, or `bytes=-5`. The result is empty if it starts past the end, and
/// `None` for anything else, which HTTP allows a server to ignore.
fn parse_range(range: &str, length: usize) -> Option<Range<usize>> {
    let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
    if start.is_empty() {
        return Some(length.saturating_sub(end.parse().ok()?)..length);
    }
    let start: usize = start.parse().ok()?;
    let end = if end.is_empty() { length } else { end.parse::<usize>().ok()?.saturating_add(1) };
    if start >= length {
        return Some(0..0);
    }
    (start < end).then_some(start..end.min(length))
}

/// Turns `my%20song.mp3` into `my song.mp3`.
fn percent_decode(path: &str) -> String {
    let mut parts = path.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        match part.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                bytes.extend(&part.as_bytes()[2..]);
            }
            None => bytes.extend([b"%", part.as_bytes()].concat()),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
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
