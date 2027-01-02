//! Which file of a built site answers a request.

use crate::link::expand;
use crate::manifest::extension;
use crate::serve::{Request, Response};
use anyhow::Result;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Normalizes a server base path to start and end with `/`.
pub fn normalize_base(base: &str) -> String {
    let trimmed = base.trim_matches('/');
    if trimmed.is_empty() { "/".into() } else { format!("/{trimmed}/") }
}

/// One entry served by [`Site`]: generated output bytes or a file streamed from disk.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Entry {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// Files that are served from a directory of the server.
#[derive(Default)]
pub struct Site {
    /// URL path that starts and ends with `/`.
    pub base: String,
    /// Output path to content or disk path.
    pub files: BTreeMap<String, Entry>,
}

impl Site {
    /// Indexes everything in `directory` without reading file bytes into memory.
    pub fn read(directory: &Path, base: &str) -> Result<Site> {
        let files = expand(vec![(".".into(), directory.to_path_buf())])?
            .into_iter()
            .map(|(path, file)| (path, Entry::File(file)))
            .collect();
        Ok(Site { base: normalize_base(base), files })
    }

    /// Answers like a static host: directories have an `index.html`, which also answers for paths
    /// below it that name no file, so that client-side routes work after a reload.
    pub fn respond(&self, request: &Request) -> Response {
        let requested = format!("/{}", request.path);
        let Some(path) = requested.strip_prefix(&self.base) else {
            let is_outside = !request.path.is_empty() && format!("{requested}/") != self.base;
            return if is_outside {
                Response::NotFound
            } else {
                Response::Redirect(format!("{}{}", self.base, request.query))
            };
        };
        if let Some(entry) = self.files.get(path) {
            let is_page = extension(path) == "html";
            return if is_page {
                self.page(path)
            } else {
                match entry {
                    Entry::Bytes(content) => Response::Found(content.clone()),
                    Entry::File(file) => Response::File(file.clone()),
                }
            };
        }
        let directory = path.trim_end_matches('/');
        if directory != path || path.is_empty() {
            let index = format!("{directory}/index.html");
            let index = index.trim_start_matches('/');
            if self.files.contains_key(index) {
                return self.page(index);
            }
        } else if self.files.contains_key(&format!("{path}/index.html")) {
            return Response::Redirect(format!("/{}/{}", request.raw_path, request.query));
        }
        if !request.accepts_html || !extension(path).is_empty() {
            return Response::NotFound;
        }
        let parents = Path::new(path).ancestors().skip(1);
        let mut indexes = parents.map(|parent| parent.join("index.html").display().to_string());
        let index = indexes.find(|index| self.files.contains_key(index));
        index.map_or(Response::NotFound, |index| self.page(&index))
    }

    fn page(&self, path: &str) -> Response {
        match &self.files[path] {
            Entry::Bytes(content) => Response::Page(content.clone()),
            Entry::File(file) => fs::read(file).map_or(Response::NotFound, Response::Page),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(base: &str) -> Site {
        let files = ["index.html", "app.mjs", "admin/index.html"];
        let files = files.map(|path| (path.to_string(), Entry::Bytes(path.as_bytes().to_vec())));
        Site { base: base.into(), files: files.into() }
    }

    /// What a browser gets when it navigates to `path`.
    fn open(site: &Site, path: &str) -> String {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let path = path.trim_start_matches('/').to_string();
        let query = if query.is_empty() { String::new() } else { format!("?{query}") };
        let request = Request {
            raw_path: path.clone(),
            path,
            query,
            body: String::new(),
            accepts_html: true,
        };
        match site.respond(&request) {
            Response::Found(content) => format!("file {}", String::from_utf8(content).unwrap()),
            Response::File(path) => format!("file {}", fs::read_to_string(path).unwrap()),
            Response::Page(content) => format!("page {}", String::from_utf8(content).unwrap()),
            Response::Redirect(to) => format!("to {to}"),
            Response::NotFound => "none".into(),
            Response::Events(_) => unreachable!(),
        }
    }

    #[test]
    fn respond_finds_pages_of_directories() {
        // Arrange: a site with a nested page.
        let site = site("/");

        // Act: open both pages, with and without the last slash.
        let opened =
            ["/", "/admin/", "/admin?tab=1", "/admin/index.html"].map(|path| open(&site, path));

        // Assert: relative URLs on the nested page work, as its address ends with a slash.
        let admin = "page admin/index.html";
        assert_eq!(opened, ["page index.html", admin, "to /admin/?tab=1", admin]);
    }

    #[test]
    fn respond_unknown_route_is_nearest_page() {
        // Arrange: a site with a nested page.
        let site = site("/");

        // Act: open two client-side routes and two files that do not exist.
        let opened = ["/users/7", "/admin/users/7", "/old.mjs", "/admin/logo.png"]
            .map(|path| open(&site, path));

        // Assert: only routes have a page.
        assert_eq!(opened, ["page index.html", "page admin/index.html", "none", "none"]);
    }

    #[test]
    fn respond_only_serves_below_base() {
        // Arrange: a site in a directory.
        let site = site("/static/");

        // Act: open the root, the directory, a file, and a path outside.
        let opened = ["/", "/static", "/static/", "/static/app.mjs", "/app.mjs", "/other"]
            .map(|path| open(&site, path));

        // Assert: the root leads there and nothing else is found.
        let to = "to /static/";
        assert_eq!(opened, [to, to, "page index.html", "file app.mjs", "none", "none"]);
    }

    #[test]
    fn normalize_base_prevents_prefix_collisions() {
        // Arrange: base flags missing leading or trailing slashes and a site served under `/app`.
        let normalized = ["/", "", "///", "/app", "app", "/app/", "a/b"].map(normalize_base);
        let site = site(&normalize_base("/app"));

        // Act: request a file under `/app/` and a sibling sharing the `/app` prefix.
        let opened = ["/app/app.mjs", "/apppatch.mjs", "/app"].map(|path| open(&site, path));

        // Assert: every base starts and ends with `/` and `/apppatch.mjs` does not match `/app/`.
        assert_eq!(normalized, ["/", "/", "/", "/app/", "/app/", "/app/", "/a/b/"]);
        assert_eq!(opened, ["file app.mjs", "none", "to /app/"]);
    }
}
