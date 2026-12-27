//! Type-checks one library with tsrs, the Rust port of the TypeScript compiler.
//!
//! The compiler expects an installed project, so one is laid out in a temporary directory:
//!
//! ```text
//! src/<logical path>                 first-party sources
//! node_modules/<name>                links to the packages that first-party code imports
//! npm/<n>/node_modules/<name>        one package, next to links to its own dependencies
//! tsconfig.json
//! ```

use crate::manifest::{Library, Loader, TsConfig, TypecheckSpec, extension, is_declaration};
use crate::resolve::{Graph, Node};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Fails if the library has type errors. Errors in its dependencies are theirs to report.
pub fn typecheck(root: &Path, spec: TypecheckSpec, tsrs: &Path) -> Result<()> {
    let TypecheckSpec { library, libraries, packages, types, options } = spec;
    let graph = Graph::new(libraries, packages, &[])?;
    let Some(Node::Library(index)) = graph.node(&library) else {
        bail!("no library {library}");
    };
    let library = &graph.libraries[index];
    let directory = tempfile::tempdir()?;
    let directory = fs::canonicalize(directory.path())?;
    let project = Project { root, directory, graph: &graph, types, options };
    project.write_sources()?;
    project.write_packages()?;
    project.link_direct_packages(library)?;
    let config = serde_json::to_vec_pretty(&project.tsconfig(library))?;
    fs::write(project.directory.join("tsconfig.json"), config)?;
    let output = Command::new(root.join(tsrs))
        .args(["--project", ".", "--pretty", "false"])
        .current_dir(&project.directory)
        .output()
        .with_context(|| format!("running {}", tsrs.display()))?;
    let report = String::from_utf8_lossy(&output.stdout);
    let errors = own_errors(&report, library);
    ensure!(errors.is_empty(), "{} has type errors:\n{errors}", library.id);
    // Without a file to blame, a failure is about the configuration or the compiler itself.
    let is_reported =
        report.lines().any(|line| line.starts_with("src/") || line.starts_with("npm/"));
    if !output.status.success() && !is_reported {
        bail!("{}: {report}{}", library.id, String::from_utf8_lossy(&output.stderr));
    }
    Ok(())
}

/// Keeps errors in the library's files, with the indented lines that explain them, and errors that
/// name no file.
fn own_errors(report: &str, library: &Library) -> String {
    let mut errors = String::new();
    let mut is_own = false;
    for line in report.lines() {
        if !line.starts_with(' ') {
            let path = line.split('(').next().unwrap_or_default();
            is_own = line.starts_with("error ")
                || path.strip_prefix("src/").is_some_and(|path| library.srcs.contains_key(path));
        }
        if is_own {
            errors += line.strip_prefix("src/").unwrap_or(line);
            errors += "\n";
        }
    }
    errors
}

struct Project<'a> {
    root: &'a Path,
    directory: PathBuf,
    graph: &'a Graph,
    /// Import name to id of packages that only provide types.
    types: BTreeMap<String, String>,
    options: Map<String, Value>,
}

impl Project<'_> {
    fn package_directory(&self, number: usize, name: &str) -> PathBuf {
        self.directory.join(format!("npm/{number}/node_modules/{name}"))
    }

    fn write_sources(&self) -> Result<()> {
        for library in &self.graph.libraries {
            for (path, file) in &library.srcs {
                if matches!(library.loader(path), Loader::Code | Loader::Json) {
                    copy(&self.root.join(file), &self.directory.join("src").join(path))?;
                }
            }
        }
        Ok(())
    }

    fn write_packages(&self) -> Result<()> {
        for (number, package) in self.graph.packages.iter().enumerate() {
            let directory = self.package_directory(number, &package.name);
            copy_types(&self.root.join(&package.directory), &directory)?;
            for (name, id) in &package.deps {
                self.link_package(id, &self.package_directory(number, name))?;
            }
        }
        Ok(())
    }

    /// Links `id` at `at` if it is a package. Libraries are found through `paths` instead.
    fn link_package(&self, id: &str, at: &Path) -> Result<()> {
        let Some(Node::Package(number)) = self.graph.node(id) else {
            return Ok(());
        };
        link(&self.package_directory(number, &self.graph.packages[number].name), at)
    }

    /// Makes packages visible to first-party code. The checked library chooses first, because its
    /// dependencies may use other versions.
    fn link_direct_packages(&self, library: &Library) -> Result<()> {
        let others = self.graph.libraries.iter().filter(|other| other.id != library.id);
        let others = others.flat_map(|library| &library.deps);
        let mut wanted: BTreeMap<&str, &str> = BTreeMap::new();
        for (name, id) in library.deps.iter().chain(&self.types).chain(others) {
            wanted.entry(name).or_insert(id);
        }
        // Types that dependencies use in their public signatures.
        for package in &self.graph.packages {
            if package.name.starts_with("@types/") {
                wanted.entry(&package.name).or_insert(&package.id);
            }
        }
        for (name, id) in wanted {
            self.link_package(id, &self.directory.join("node_modules").join(name))?;
        }
        Ok(())
    }

    fn tsconfig(&self, library: &Library) -> Value {
        let own = library.srcs.keys().filter(|path| library.loader(path) == Loader::Code);
        let own = own.filter(|path| is_typescript(path));
        let declarations = self.graph.libraries.iter().flat_map(|library| library.srcs.keys());
        let declarations = declarations.filter(|path| is_declaration(path));
        let files: BTreeSet<_> =
            own.chain(declarations).map(|path| format!("src/{path}")).collect();
        let files: Vec<_> = files.into_iter().chain(self.asset_types()).collect();
        let mut options = compiler_options(&library.tsconfig);
        let types = self.types.keys().filter_map(|name| name.strip_prefix("@types/"));
        options.insert("types".into(), types.collect());
        options.insert("paths".into(), json!(self.import_paths()));
        options.extend(self.options.clone());
        json!({"compilerOptions": options, "files": files})
    }

    /// Import specifier to file, for named libraries and packages with an `exports` override.
    fn import_paths(&self) -> BTreeMap<String, [String; 1]> {
        let mut paths = BTreeMap::new();
        for library in self.graph.libraries.iter().filter(|library| !library.name.is_empty()) {
            let only = library.srcs.keys().find(|path| !is_declaration(path));
            let default = || only.map(|path| BTreeMap::from([(".".to_string(), path.clone())]));
            for (subpath, path) in library.exports.clone().or_else(default).unwrap_or_default() {
                paths.insert(
                    format!("{}{}", library.name, &subpath[1..]),
                    [format!("./src/{path}")],
                );
            }
        }
        for (number, package) in self.graph.packages.iter().enumerate() {
            let name = &package.name;
            for (subpath, path) in &package.exports {
                let file = format!("./npm/{number}/node_modules/{name}/{path}");
                paths.insert(format!("{name}{}", &subpath[1..]), [file]);
            }
        }
        paths
    }

    /// Writes declarations for stylesheets and assets, as the bundler presents them.
    fn asset_types(&self) -> Option<String> {
        let mut modules = BTreeMap::new();
        for library in &self.graph.libraries {
            for path in library.srcs.keys() {
                let exported = match library.loader(path) {
                    Loader::Code | Loader::Json => continue,
                    Loader::Css => "Record<string, string>",
                    Loader::Text | Loader::DataUrl | Loader::Url => "string",
                };
                modules.insert(extension(path), exported);
            }
        }
        let declarations: String = modules
            .iter()
            .map(|(extension, exported)| {
                format!("declare module \"*.{extension}\" {{ const value: {exported}; export default value; }}\n")
            })
            .collect();
        let name = "assets.d.ts";
        fs::write(self.directory.join(name), declarations).ok()?;
        Some(name.to_string())
    }
}

/// Settings that match how the runner compiles and resolves modules.
fn compiler_options(tsconfig: &TsConfig) -> Map<String, Value> {
    let mut options = json!({
        "strict": true,
        "noEmit": true,
        "skipLibCheck": true,
        "target": "esnext",
        "lib": ["esnext", "dom", "dom.iterable"],
        "module": "esnext",
        "moduleResolution": "bundler",
        "resolveJsonModule": true,
        "allowJs": true,
        "allowImportingTsExtensions": true,
        // Modules are compiled one at a time.
        "isolatedModules": true,
        "jsx": if tsconfig.jsx_factory.is_some() { "react" } else { "react-jsx" },
    });
    let set = [
        ("jsxImportSource", &tsconfig.jsx_import_source),
        ("jsxFactory", &tsconfig.jsx_factory),
        ("jsxFragmentFactory", &tsconfig.jsx_fragment_factory),
    ];
    for (name, value) in set {
        if let Some(value) = value {
            options[name] = json!(value);
        }
    }
    if tsconfig.experimental_decorators {
        options["experimentalDecorators"] = json!(true);
    }
    match options {
        Value::Object(options) => options,
        _ => Map::new(),
    }
}

fn is_typescript(path: &str) -> bool {
    matches!(extension(path), "ts" | "tsx" | "mts" | "cts")
}

/// Copies the files that the compiler reads. JavaScript is left empty: its presence is enough to
/// tell a package without types from one that is missing.
fn copy_types(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let source = entry?.path();
        let target = to.join(source.file_name().context("file without a name")?);
        if source.is_dir() {
            copy_types(&source, &target)?;
            continue;
        }
        match extension(&source.to_string_lossy()) {
            "ts" | "tsx" | "mts" | "cts" | "json" => copy(&source, &target)?,
            "js" | "mjs" | "cjs" | "jsx" => crate::manifest::write_file(&target, "")?,
            _ => {}
        }
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    let content = fs::read(from).with_context(|| format!("reading {}", from.display()))?;
    crate::manifest::write_file(to, content)
}

/// Links a directory, unless a real package already has that name.
fn link(target: &Path, at: &Path) -> Result<()> {
    if at.symlink_metadata().is_ok() {
        return Ok(());
    }
    fs::create_dir_all(at.parent().context("link without a directory")?)?;
    symlink(target, at).with_context(|| format!("linking {}", at.display()))
}
