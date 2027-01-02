//! A small local HTTP server for the dev server and browser tests.

use crate::manifest::extension;
use anyhow::Result;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;

const HTML: &str = "text/html; charset=utf-8";

pub struct Request {
    /// Decoded path without the leading slash or query.
    pub path: String,
    /// `path` as it was sent.
    pub raw_path: String,
    /// Empty, or starts with `?`.
    pub query: String,
    pub body: String,
    /// Whether a page is an acceptable answer, as when a browser navigates.
    pub accepts_html: bool,
}

pub enum Response {
    /// A file buffered in memory, whose type follows from the requested path.
    Found(Vec<u8>),
    /// A file streamed directly from disk, whose type follows from the requested path.
    File(PathBuf),
    /// An HTML page, whatever the path is.
    Page(Vec<u8>),
    /// The URL to use instead.
    Redirect(String),
    /// A stream of server-sent events, one for each line, until the client leaves.
    Events(Receiver<String>),
    NotFound,
}

/// Calls `respond` for every request, several at once, until a connection arrives while `is_over`.
pub fn serve(
    listener: &TcpListener,
    is_over: &AtomicBool,
    respond: impl Fn(&Request) -> Response + Sync,
) -> Result<()> {
    thread::scope(|scope| {
        for stream in listener.incoming() {
            let stream = stream?;
            if is_over.load(Ordering::Relaxed) {
                break;
            }
            // Browsers open spare connections and drop others, so each gets a thread and a failed
            // exchange is not an error.
            scope.spawn(|| answer(stream, &respond));
        }
        Ok(())
    })
}

fn answer(mut stream: TcpStream, respond: &impl Fn(&Request) -> Response) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let is_head = words.next() == Some("HEAD");
    let target = words.next().unwrap_or("/").trim_start_matches('/');
    let (raw_path, query) = target.split_at(target.find('?').unwrap_or(target.len()));
    let mut accepts_html = false;
    let mut length = 0;
    let mut range = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        let (name, value) = header.split_once(':').unwrap_or_default();
        match name.to_ascii_lowercase().as_str() {
            "accept" => accepts_html = value.contains("text/html"),
            "content-length" => length = value.trim().parse()?,
            "range" => range = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let mut body = String::new();
    reader.take(length).read_to_string(&mut body)?;
    let request = Request {
        path: percent_decode(raw_path),
        raw_path: raw_path.into(),
        query: query.into(),
        body,
        accepts_html,
    };
    match respond(&request) {
        Response::Found(content) => {
            send_bytes(&mut stream, "200 OK", content_type(&request.path), &content, &range, is_head)
        }
        Response::Page(content) => send_bytes(&mut stream, "200 OK", HTML, &content, &range, is_head),
        Response::File(path) => send_file(&mut stream, content_type(&request.path), &path, &range, is_head),
        Response::NotFound => {
            send_bytes(&mut stream, "404 Not Found", "text/plain", b"not found\n", &None, is_head)
        }
        Response::Redirect(url) => {
            write!(
                stream,
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {url}\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
            )?;
            Ok(())
        }
        Response::Events(events) => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
            )?;
            for event in events {
                write!(stream, "data: {event}\n\n")?;
            }
            Ok(())
        }
    }
}

fn negotiate_range(
    base_status: &'static str,
    total: usize,
    range: &Option<String>,
) -> (&'static str, String, Range<usize>) {
    if base_status != "200 OK" {
        return (base_status, String::new(), 0..total);
    }
    let Some(span) = range.as_deref().and_then(|value| parse_range(value, total)) else {
        return (base_status, String::new(), 0..total);
    };
    if span.is_empty() {
        return ("416 Range Not Satisfiable", format!("Content-Range: bytes */{total}\r\n"), 0..0);
    }
    let header = format!("Content-Range: bytes {}-{}/{total}\r\n", span.start, span.end - 1);
    ("206 Partial Content", header, span)
}

fn send_bytes(
    stream: &mut TcpStream,
    base_status: &'static str,
    mime: &str,
    content: &[u8],
    range: &Option<String>,
    is_head: bool,
) -> Result<()> {
    let (status, content_range, span) = negotiate_range(base_status, content.len(), range);
    let body = &content[span];
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n{content_range}Accept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if !is_head {
        stream.write_all(body)?;
    }
    Ok(())
}

fn send_file(
    stream: &mut TcpStream,
    mime: &str,
    path: &Path,
    range: &Option<String>,
    is_head: bool,
) -> Result<()> {
    let Ok(mut file) = File::open(path) else {
        return send_bytes(stream, "404 Not Found", "text/plain", b"not found\n", &None, is_head);
    };
    let total = file.metadata()?.len() as usize;
    let (status, content_range, span) = negotiate_range("200 OK", total, range);
    let len = span.len();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {len}\r\n{content_range}Accept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    )?;
    if !is_head && len > 0 {
        if span.start > 0 {
            file.seek(SeekFrom::Start(span.start as u64))?;
        }
        io::copy(&mut file.take(len as u64), stream)?;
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
        "" | "html" => HTML,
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
