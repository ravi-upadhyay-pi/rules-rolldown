//! Bundles stylesheets with Lightning CSS.

use crate::link::split_url_suffix;
use anyhow::{Context, Result, anyhow};
use lightningcss::bundler::{Bundler, ResolveResult, SourceProvider};
use lightningcss::css_modules::{Config, CssModuleReference};
use lightningcss::dependencies::{Dependency, DependencyOptions};
use lightningcss::printer::PrinterOptions;
use lightningcss::rules::CssRule;
use lightningcss::stylesheet::{MinifyOptions, ParserOptions, StyleSheet};
use lightningcss::targets::{Browsers, Targets};
use lightningcss::traits::ToCss;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

/// A stylesheet after its `@import`s are inlined.
#[derive(Debug)]
pub struct Stylesheet {
    /// `@import`s of files on other servers, and layers that are declared before them. Browsers
    /// ignore them below other rules, so they come before the `code` of every stylesheet in a file.
    pub head: String,
    /// CSS in which each local `url()` is a placeholder.
    pub code: String,
    /// `url()` references as `(placeholder, url, file containing it)`.
    pub urls: Vec<(String, String, PathBuf)>,
    /// Class names of a `.module.css` file.
    pub classes: BTreeMap<String, String>,
    /// All local stylesheets collected while bundling, including the entry and nested `@import`s.
    pub files: Vec<PathBuf>,
}

/// How to write CSS.
#[derive(Clone, Debug, Default)]
pub struct Output {
    /// Whether to merge and shorten rules.
    pub compress: bool,
    pub whitespace: bool,
    pub drop_legal_comments: bool,
    /// Browsers whose missing features are written in another way.
    pub browsers: Option<Browsers>,
}

/// Reads and resolves files for [`bundle`].
pub trait CssHost {
    fn read(&self, file: &Path) -> Result<String>;
    fn resolve(&self, importer: &Path, specifier: &str) -> Result<PathBuf>;
}

/// Local files referenced by `@import` and `url()`.
pub fn imports(code: &str) -> Result<BTreeSet<String>> {
    let imports = dependencies(code)?.into_iter().filter_map(|dependency| match dependency {
        Dependency::Import(import) => is_local(&import.url).then_some(import.url),
        Dependency::Url(url) => {
            let path = split_url_suffix(&url.url).0;
            (is_local(&url.url) && is_local(path)).then_some(path.to_string())
        }
    });
    Ok(imports.collect())
}

/// Inlines `@import`s of `entry` in cascade order.
pub fn bundle(host: &impl CssHost, root: &Path, entry: &Path) -> Result<Stylesheet> {
    let sources = Sources::collect(host, entry)?;
    let is_module = entry.to_string_lossy().ends_with(".module.css");
    let options =
        ParserOptions { css_modules: is_module.then(Config::default), ..ParserOptions::default() };
    let mut sheet =
        Bundler::new(&sources, None, options).bundle(entry).map_err(|error| anyhow!("{error}"))?;
    let last_import = sheet.rules.0.iter().rposition(|rule| matches!(rule, CssRule::Import(_)));
    let head = sheet.rules.0.drain(..last_import.map_or(0, |position| position + 1));
    let head = head.map(|rule| rule.to_css_string(PrinterOptions::default()));
    let head = head.collect::<Result<Vec<_>, _>>().map_err(|error| anyhow!("{error}"))?.join("\n");
    let root = root.to_string_lossy();
    let printed = sheet
        .to_css(PrinterOptions {
            project_root: Some(&root),
            analyze_dependencies: Some(DependencyOptions::default()),
            ..PrinterOptions::default()
        })
        .map_err(|error| anyhow!("{error}"))?;
    let mut code = printed.code;
    let mut urls = Vec::new();
    for dependency in printed.dependencies.unwrap_or_default() {
        match dependency {
            Dependency::Url(url) if is_local(&url.url) => {
                urls.push((url.placeholder, url.url, PathBuf::from(url.loc.file_path)));
            }
            Dependency::Url(url) => code = code.replace(&url.placeholder, &escape_string(&url.url)),
            Dependency::Import(import) => {
                code = code.replace(&import.placeholder, &escape_string(&import.url));
            }
        }
    }
    let classes = printed.exports.unwrap_or_default().into_iter();
    let classes = classes
        .map(|(class, export)| {
            let composed = export.composes.into_iter().map(|reference| match reference {
                CssModuleReference::Local { name }
                | CssModuleReference::Global { name }
                | CssModuleReference::Dependency { name, .. } => name,
            });
            let names: Vec<_> = [export.name].into_iter().chain(composed).collect();
            (class, names.join(" "))
        })
        .collect();
    let mut files: Vec<PathBuf> = sources.code.keys().cloned().collect();
    files.sort();
    Ok(Stylesheet { head, code, urls, classes, files })
}

/// Writes the final form of `code`, which may consist of several stylesheets.
pub fn finish(code: &str, output: &Output) -> Result<String> {
    let mut sheet =
        StyleSheet::parse(code, ParserOptions::default()).map_err(|error| anyhow!("{error}"))?;
    if output.drop_legal_comments {
        sheet.license_comments.clear();
    }
    let targets = Targets::from(output.browsers);
    // Also adds the prefixes that browsers need.
    if output.compress || output.browsers.is_some() {
        sheet
            .minify(MinifyOptions { targets, ..Default::default() })
            .map_err(|error| anyhow!("{error}"))?;
    }
    let printer = PrinterOptions { minify: output.whitespace, targets, ..Default::default() };
    Ok(sheet.to_css(printer).map_err(|error| anyhow!("{error}"))?.code)
}

/// The oldest browsers that support a `target` such as `es2020` or `chrome100,safari16.4`; `None` if
/// it names no browser and no edition older than what every browser has.
pub fn browsers(target: &str) -> Result<Option<Browsers>> {
    let mut browsers = Browsers::default();
    for name in target.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let lower = name.to_ascii_lowercase();
        match edition_browsers(&lower) {
            Some(versions) => {
                for (browser, version) in versions {
                    require(&mut browsers, browser, *version);
                }
            }
            None => {
                let start = lower.find(|character: char| character.is_ascii_digit());
                let (browser, version) = lower.split_at(start.unwrap_or(lower.len()));
                if !browser.starts_with("es") {
                    let version = parse_version(version);
                    let version = version.with_context(|| format!("invalid `target`: {name}"))?;
                    require(&mut browsers, browser, version);
                }
            }
        }
    }
    Ok((browsers != Browsers::default()).then_some(browsers))
}

/// First versions of the major browsers with all of an edition of ECMAScript.
fn edition_browsers(edition: &str) -> Option<&'static [(&'static str, (u32, u32))]> {
    Some(match edition {
        "es2015" => {
            &[("chrome", (49, 0)), ("edge", (13, 0)), ("safari", (10, 0)), ("firefox", (44, 0))]
        }
        "es2016" => {
            &[("chrome", (50, 0)), ("edge", (13, 0)), ("safari", (10, 0)), ("firefox", (43, 0))]
        }
        "es2017" => {
            &[("chrome", (58, 0)), ("edge", (15, 0)), ("safari", (11, 0)), ("firefox", (52, 0))]
        }
        "es2018" => {
            &[("chrome", (63, 0)), ("edge", (79, 0)), ("safari", (12, 0)), ("firefox", (58, 0))]
        }
        "es2019" => {
            &[("chrome", (73, 0)), ("edge", (79, 0)), ("safari", (12, 1)), ("firefox", (64, 0))]
        }
        "es2020" => {
            &[("chrome", (80, 0)), ("edge", (80, 0)), ("safari", (14, 1)), ("firefox", (80, 0))]
        }
        "es2021" => {
            &[("chrome", (85, 0)), ("edge", (85, 0)), ("safari", (14, 1)), ("firefox", (80, 0))]
        }
        "es2022" => {
            &[("chrome", (94, 0)), ("edge", (94, 0)), ("safari", (16, 4)), ("firefox", (93, 0))]
        }
        "es2023" => {
            &[("chrome", (110, 0)), ("edge", (110, 0)), ("safari", (16, 4)), ("firefox", (115, 0))]
        }
        "es2024" => {
            &[("chrome", (119, 0)), ("edge", (119, 0)), ("safari", (17, 4)), ("firefox", (128, 0))]
        }
        _ => return None,
    })
}

fn parse_version(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.').map(str::parse);
    let major = parts.next()?.ok()?;
    Some((major, parts.next().transpose().ok()?.unwrap_or_default()))
}

/// Adds a version, keeping an older one. Targets that are not browsers have no CSS.
fn require(browsers: &mut Browsers, browser: &str, (major, minor): (u32, u32)) {
    let oldest = match browser {
        "chrome" => &mut browsers.chrome,
        "edge" => &mut browsers.edge,
        "firefox" => &mut browsers.firefox,
        "ie" => &mut browsers.ie,
        "ios" => &mut browsers.ios_saf,
        "opera" => &mut browsers.opera,
        "safari" => &mut browsers.safari,
        "samsung" => &mut browsers.samsung,
        _ => return,
    };
    let version = major << 16 | minor << 8;
    *oldest = Some(oldest.map_or(version, |other| other.min(version)));
}

/// JavaScript exporting a `.module.css` file's class names.
pub fn classes_module(classes: &BTreeMap<String, String>) -> String {
    format!("export default {};\n", Value::from_iter(classes.clone()))
}

/// Escapes a URL for substitution inside a CSS double-quoted string.
pub(crate) fn escape_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            control if control.is_control() => {
                escaped.push('\\');
                escaped.push_str(&format!("{:x} ", control as u32));
            }
            other => escaped.push(other),
        }
    }
    escaped
}

fn dependencies(code: &str) -> Result<Vec<Dependency>> {
    let sheet =
        StyleSheet::parse(code, ParserOptions::default()).map_err(|error| anyhow!("{error}"))?;
    let options = PrinterOptions {
        analyze_dependencies: Some(DependencyOptions { remove_imports: true }),
        ..PrinterOptions::default()
    };
    let printed = sheet.to_css(options).map_err(|error| anyhow!("{error}"))?;
    Ok(printed.dependencies.unwrap_or_default())
}

fn is_local(url: &str) -> bool {
    !url.is_empty() && !url.starts_with(['#', '/']) && !url.contains(':')
}

/// Every stylesheet reachable through `@import`, read before bundling starts.
#[derive(Debug, Default)]
struct Sources {
    code: HashMap<PathBuf, String>,
    imports: HashMap<(PathBuf, String), PathBuf>,
}

impl Sources {
    fn collect(host: &impl CssHost, entry: &Path) -> Result<Sources> {
        let mut sources = Sources::default();
        let mut pending = vec![entry.to_path_buf()];
        while let Some(file) = pending.pop() {
            if sources.code.contains_key(&file) {
                continue;
            }
            let code = host.read(&file)?;
            for dependency in dependencies(&code).with_context(|| file.display().to_string())? {
                let Dependency::Import(import) = dependency else {
                    continue;
                };
                if is_local(&import.url) {
                    let target = host.resolve(&file, &import.url)?;
                    pending.push(target.clone());
                    sources.imports.insert((file.clone(), import.url), target);
                }
            }
            sources.code.insert(file, code);
        }
        Ok(sources)
    }
}

#[derive(Debug)]
struct Missing(String);

impl fmt::Display for Missing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "stylesheet {} was not collected", self.0)
    }
}

impl std::error::Error for Missing {}

impl SourceProvider for Sources {
    type Error = Missing;

    fn read<'a>(&'a self, file: &Path) -> Result<&'a str, Missing> {
        let code = self.code.get(file).map(String::as_str);
        code.ok_or_else(|| Missing(file.display().to_string()))
    }

    fn resolve(&self, specifier: &str, importer: &Path) -> Result<ResolveResult, Missing> {
        let key = (importer.to_path_buf(), specifier.to_string());
        Ok(match self.imports.get(&key) {
            Some(file) => ResolveResult::File(file.clone()),
            None => ResolveResult::External(specifier.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_url_with_query_and_fragment_strips_suffix() {
        // Arrange: CSS with local URLs carrying fragment/query suffixes alongside ignored URLs.
        let code = r##"
            @import "./theme.css";
            @import "https://fonts.example/font.css?family=Inter";
            @font-face { src: url("./font.woff#iefix"), url("./alt.woff?v=1#top"); }
            .a { background: url("./bg.png?v=2"); filter: url("#blur"); mask: url("?raw"); }
        "##;

        // Act: collect local CSS imports.
        let found = imports(code).unwrap();

        // Assert: query/fragment suffixes are stripped and non-file URLs are omitted.
        let expected: BTreeSet<String> = ["./theme.css", "./font.woff", "./alt.woff", "./bg.png"]
            .into_iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found, expected);
    }

    struct MapHost(HashMap<PathBuf, &'static str>);

    impl CssHost for MapHost {
        fn read(&self, file: &Path) -> Result<String> {
            self.0
                .get(file)
                .map(|code| (*code).to_string())
                .ok_or_else(|| anyhow!("missing {}", file.display()))
        }

        fn resolve(&self, importer: &Path, specifier: &str) -> Result<PathBuf> {
            Ok(importer.parent().unwrap_or(Path::new("")).join(specifier))
        }
    }

    #[test]
    fn bundle_and_finish_data_url_with_quotes_backslash_and_control_succeeds() {
        // Arrange: a stylesheet with an SVG data URL containing double quotes, plus backslash and control chars.
        let css = ".icon { background: url('data:image/svg+xml,<svg xmlns=\"http://www.w3.org/2000/svg\"/>'); } .raw { background: url(\"https://example.test/a\\\\b\\a c\"); }";
        let host = MapHost(HashMap::from([(PathBuf::from("/app/a.css"), css)]));

        // Act: bundle and finish the stylesheet.
        let sheet = bundle(&host, Path::new("/"), Path::new("/app/a.css")).unwrap();
        let output = finish(&sheet.code, &Output::default()).unwrap();

        // Assert: substituted URLs are valid CSS strings and preserve quotes, backslash, and control escapes.
        assert!(output.contains(r#"xmlns=\"http://www.w3.org/2000/svg\""#), "{output}");
        assert!(output.contains(r#"a\\b"#), "{output}");
        assert!(output.contains(r#"\a c"#), "{output}");
    }

    #[test]
    fn bundle_nested_imports_records_all_collected_files() {
        // Arrange: an entry stylesheet importing a file that imports a third stylesheet.
        let host = MapHost(HashMap::from([
            (PathBuf::from("/app/main.css"), "@import './mid.css';\n.main { color: red; }"),
            (PathBuf::from("/app/mid.css"), "@import './leaf.css';\n.mid { color: green; }"),
            (PathBuf::from("/app/leaf.css"), ".leaf { color: blue; }"),
        ]));

        // Act: bundle the entry stylesheet.
        let sheet = bundle(&host, Path::new("/"), Path::new("/app/main.css")).unwrap();

        // Assert: every collected file is recorded in sorted order.
        assert_eq!(
            sheet.files,
            [
                PathBuf::from("/app/leaf.css"),
                PathBuf::from("/app/main.css"),
                PathBuf::from("/app/mid.css"),
            ]
        );
    }
}
