//! Bundles stylesheets with Lightning CSS.

use anyhow::{Context, Result, anyhow};
use lightningcss::bundler::{Bundler, ResolveResult, SourceProvider};
use lightningcss::css_modules::{Config, CssModuleReference};
use lightningcss::dependencies::{Dependency, DependencyOptions};
use lightningcss::printer::PrinterOptions;
use lightningcss::stylesheet::{ParserOptions, StyleSheet};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

/// A stylesheet after its `@import`s are inlined.
#[derive(Debug)]
pub struct Stylesheet {
    /// CSS in which each local `url()` is a placeholder.
    pub code: String,
    /// `url()` references as `(placeholder, url, file containing it)`.
    pub urls: Vec<(String, String, PathBuf)>,
    /// Class names of a `.module.css` file.
    pub classes: BTreeMap<String, String>,
}

/// Reads and resolves files for [`bundle`].
pub trait CssHost {
    fn read(&self, file: &Path) -> Result<String>;
    fn resolve(&self, importer: &Path, specifier: &str) -> Result<PathBuf>;
}

/// Local files referenced by `@import` and `url()`.
pub fn imports(code: &str) -> Result<BTreeSet<String>> {
    let imports = dependencies(code)?.into_iter().map(|dependency| match dependency {
        Dependency::Import(import) => import.url,
        Dependency::Url(url) => url.url,
    });
    Ok(imports.filter(|url| is_local(url)).collect())
}

/// Inlines `@import`s of `entry` in cascade order.
pub fn bundle(host: &impl CssHost, root: &Path, entry: &Path, minify: bool) -> Result<Stylesheet> {
    let sources = Sources::collect(host, entry)?;
    let is_module = entry.to_string_lossy().ends_with(".module.css");
    let options =
        ParserOptions { css_modules: is_module.then(Config::default), ..ParserOptions::default() };
    let sheet =
        Bundler::new(&sources, None, options).bundle(entry).map_err(|error| anyhow!("{error}"))?;
    let root = root.to_string_lossy();
    let printed = sheet
        .to_css(PrinterOptions {
            minify,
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
            Dependency::Url(url) => code = code.replace(&url.placeholder, &url.url),
            Dependency::Import(import) => code = code.replace(&import.placeholder, &import.url),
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
    Ok(Stylesheet { code, urls, classes })
}

/// JavaScript exporting a `.module.css` file's class names.
pub fn classes_module(classes: &BTreeMap<String, String>) -> String {
    format!("export default {};\n", Value::from_iter(classes.clone()))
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
