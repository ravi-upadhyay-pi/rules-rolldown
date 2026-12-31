//! Writes the stylesheets of a bundle, and makes dynamic imports wait for theirs.

use crate::css::{self, CssHost, Stylesheet};
use crate::link::{Host, normalize, split_url_suffix};
use crate::manifest::Loader;
use crate::styles::{Id, Modules, Plan};
use anyhow::{Context, Result, anyhow, bail};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ImportExpression};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{SourceType, Span};
use rolldown_common::{Output, OutputAsset, RollupRenderedChunk, StrOrBytes};
use rolldown_plugin::{
    HookRenderChunkArgs, HookRenderChunkOutput, HookTransformOutputMap, PluginContext,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, PoisonError};
use string_wizard::{Hires, MagicString, SourceMapOptions};

const DEFAULT_HASH_LENGTH: usize = 8;
// Preserves directory depth when rendering templates containing `[hash]` before content is hashed.
const PLACEHOLDER_HASH: &str = "0";

/// Loads stylesheets that the page does not have yet, in order. Written without recent syntax, as it
/// is added after code was lowered to the bundle's `target`.
const LOAD_STYLES: &str = r#"
function __loadStyles(paths) {
	if (typeof document === "undefined") return Promise.resolve();
	return Promise.all(paths.map(function(path) {
		var url = new URL(path, import.meta.url).href;
		var links = Array.from(document.querySelectorAll("link[rel=stylesheet]")).filter(function(link) {
			return link.href === url;
		});
		if (links.some(function(link) { return link.sheet; })) return;
		return new Promise(function(resolve, reject) {
			var link = links.find(function(link) { return link.dataset.loading; }) || links[0];
			var isNew = !link;
			if (isNew) {
				link = document.createElement("link");
				link.rel = "stylesheet";
				link.href = url;
				link.dataset.loading = "true";
			}
			link.addEventListener("load", function() {
				delete link.dataset.loading;
				resolve();
			});
			link.addEventListener("error", function() {
				if (isNew) link.remove();
				reject(new Error("cannot load " + url));
			});
			if (isNew) document.head.append(link);
		});
	}));
}
"#;

/// The stylesheets of a bundle in their final form.
#[derive(Debug, Default)]
pub(crate) struct StyleFiles {
    /// Output path and content.
    pub files: Vec<(String, String)>,
    /// Entry name to the files that a page with it loads, in order.
    pub entries: BTreeMap<String, Vec<String>>,
    /// Id of a dynamically imported module to the files that it needs first, in order.
    pub dynamic: HashMap<Id, Vec<String>>,
}

/// The bundle's modules as [`Plan`] sees them.
struct Graph<'a> {
    host: &'a Host,
    ctx: &'a PluginContext,
    /// Module to the chunk with its code.
    chunks: HashMap<Id, &'a str>,
}

impl Graph<'_> {
    /// Whether a dynamic import is not followed by loading anything, as when it is inlined.
    fn is_loaded_with(&self, id: &str, target: &str) -> bool {
        let chunk = self.chunks.get(id);
        !self.host.splits_styles || (chunk.is_some() && chunk == self.chunks.get(target))
    }
}

impl Modules for Graph<'_> {
    fn imports(&self, id: &str) -> Vec<Id> {
        let Some(info) = self.ctx.get_module_info(id) else {
            return Vec::new();
        };
        let inlined = info.dynamically_imported_ids.iter();
        let inlined = inlined.filter(|target| self.is_loaded_with(id, target));
        info.imported_ids.iter().chain(inlined).map(ToString::to_string).collect()
    }

    fn dynamic_imports(&self, id: &str) -> Vec<Id> {
        let Some(info) = self.ctx.get_module_info(id) else {
            return Vec::new();
        };
        let targets = info.dynamically_imported_ids.iter();
        targets.filter(|target| !self.is_loaded_with(id, target)).map(ToString::to_string).collect()
    }

    fn is_stylesheet(&self, id: &str) -> bool {
        self.host.loader(id) == Some(Loader::Css)
    }
}

impl Host {
    /// The bundle's stylesheets, written once and then remembered.
    pub(crate) fn style_files<'a>(
        &self,
        ctx: &PluginContext,
        chunks: impl Iterator<Item = &'a Arc<RollupRenderedChunk>>,
    ) -> Result<Arc<StyleFiles>> {
        let mut files = self.style_files.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(files) = files.as_ref() {
            return Ok(Arc::clone(files));
        }
        let chunks = chunks.flat_map(|chunk| {
            chunk.module_ids.iter().map(|id| (id.to_string(), chunk.filename.as_str()))
        });
        let graph = Graph { host: self, ctx, chunks: chunks.collect() };
        let ids: Vec<Id> = self.entries.values().cloned().collect();
        let written = Arc::new(self.write_styles(ctx, &Plan::new(&graph, &ids))?);
        *files = Some(Arc::clone(&written));
        Ok(written)
    }

    fn write_styles(&self, ctx: &PluginContext, plan: &Plan) -> Result<StyleFiles> {
        let mut written = StyleFiles::default();
        if self.omits_css {
            return Ok(written);
        }
        let mut paths = Vec::new();
        let mut by_path = HashMap::new();
        let mut single = BTreeSet::new();
        for (position, styles) in plan.files.iter().enumerate() {
            let is_whole = |entry: &&String| {
                plan.entries.get(&self.entries[*entry]).is_some_and(|files| files == &[position])
            };
            let whole: Vec<_> = self.entries.keys().filter(is_whole).collect();
            let users = |lists: &BTreeMap<Id, Vec<usize>>| -> Vec<Id> {
                let users = lists.iter().filter(|(_, files)| files.contains(&position));
                users.map(|(id, _)| id.clone()).collect()
            };
            let (template, name) = match whole.as_slice() {
                [entry] => {
                    single.insert(entry.to_string());
                    (&self.stylesheet_names.entry, entry.to_string())
                }
                _ => {
                    let users = [users(&plan.entries), users(&plan.dynamic)].concat();
                    (&self.stylesheet_names.chunk, self.style_chunk_name(&users))
                }
            };
            let code = self.join_styles(ctx, styles, &render(template, &name, PLACEHOLDER_HASH))?;
            let path = render(template, &name, &hash(&code));
            record_style(&mut written.files, &mut by_path, path.clone(), code)?;
            paths.push(path);
        }
        let named = |files: &[usize]| -> Vec<String> {
            files.iter().map(|file| paths[*file].clone()).collect()
        };
        for (entry, id) in &self.entries {
            let Some(files) = plan.entries.get(id) else {
                if self.has_stable_stylesheets {
                    let path = render(&self.stylesheet_names.entry, entry, &hash(""));
                    record_style(&mut written.files, &mut by_path, path, String::new())?;
                }
                continue;
            };
            written.entries.insert(entry.clone(), named(files));
            if single.contains(entry) {
                continue;
            }
            // Whatever is shared, one file with a known name has all styles of the entry.
            let template = &self.stylesheet_names.entry;
            let output = render(template, entry, PLACEHOLDER_HASH);
            let imports = files.iter().map(|file| relative_url(&output, &paths[*file]));
            let code: String =
                imports.map(|url| format!("@import \"{}\";\n", css::escape_string(&url))).collect();
            let path = render(template, entry, &hash(&code));
            record_style(&mut written.files, &mut by_path, path, code)?;
        }
        written.dynamic =
            plan.dynamic.iter().map(|(id, files)| (id.clone(), named(files))).collect();
        Ok(written)
    }

    /// The name of the only entry or module that uses a file.
    fn style_chunk_name(&self, users: &[Id]) -> String {
        let [user] = users else {
            return "shared".into();
        };
        let entry = self.entries.iter().find(|(_, id)| *id == user);
        let stem = || Path::new(user).file_stem().map(|stem| stem.to_string_lossy().into_owned());
        entry.map(|(name, _)| name.clone()).or_else(stem).unwrap_or_else(|| "shared".into())
    }

    /// Concatenates stylesheets into the file `output`, whose directory decides what URLs look like.
    fn join_styles(&self, ctx: &PluginContext, styles: &[Id], output: &str) -> Result<String> {
        let mut head = String::new();
        let mut code = String::new();
        for id in styles {
            let sheet = self.stylesheet(id)?;
            let mut sheet_code = sheet.code.clone();
            for (placeholder, url, importer) in &sheet.urls {
                let (path, suffix) = split_url_suffix(url);
                let file = CssHost::resolve(self, importer, path)?;
                let Some(source) = self.binary_file(&file.to_string_lossy())? else {
                    bail!("{}: `url({url})` must point to a binary asset", importer.display());
                };
                let reference = self.emit_file(ctx, &source, &file)?;
                let name = ctx.get_file_name(&reference)?;
                let url = format!("{}{suffix}", relative_url(output, &name));
                sheet_code = sheet_code.replace(placeholder, &css::escape_string(&url));
            }
            for (text, part) in [(&mut head, &sheet.head), (&mut code, &sheet_code)] {
                text.push_str(part);
                text.push('\n');
            }
        }
        css::finish(&(head + &code), &self.css).with_context(|| styles.join(", "))
    }

    /// A stylesheet with its `@import`s inlined, which is only parsed once per bundle.
    pub(crate) fn stylesheet(&self, id: &str) -> Result<Arc<Stylesheet>> {
        let known =
            self.stylesheets.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned();
        if let Some(sheet) = known {
            return Ok(sheet);
        }
        let sheet = css::bundle(self, &self.root, Path::new(id)).with_context(|| id.to_string())?;
        let sheet = Arc::new(sheet);
        let mut stylesheets = self.stylesheets.lock().unwrap_or_else(PoisonError::into_inner);
        stylesheets.insert(id.to_string(), Arc::clone(&sheet));
        Ok(sheet)
    }

    /// Makes `import()` in a chunk load the stylesheets of what it imports first.
    pub(crate) fn load_styles_first(
        &self,
        ctx: &PluginContext,
        args: &HookRenderChunkArgs<'_>,
    ) -> Result<Option<HookRenderChunkOutput>> {
        if !self.splits_styles {
            return Ok(None);
        }
        let styles = self.style_files(ctx, args.chunks.values())?;
        if styles.dynamic.is_empty() || args.chunk.dynamic_imports.is_empty() {
            return Ok(None);
        }
        let mut edges = BTreeSet::new();
        for id in &args.chunk.module_ids {
            if let Some(info) = ctx.get_module_info(id) {
                edges.extend(info.dynamically_imported_ids.iter().map(ToString::to_string));
            }
        }
        let facades: BTreeSet<&str> =
            args.chunks.values().filter_map(|chunk| chunk.facade_module_id.as_deref()).collect();
        let mut code = MagicString::new(args.code.as_str());
        for (span, specifier) in dynamic_imports(&args.code)? {
            let path = normalize(&directory(&args.chunk.filename).join(&specifier));
            let Some(chunk) = args.chunks.get(path.to_string_lossy().as_ref()) else {
                continue;
            };
            let facade = chunk.facade_module_id.as_deref();
            let modules = chunk.facade_module_id.iter().chain(&chunk.module_ids).filter(|id| {
                edges.contains(id.as_str())
                    && (facade == Some(id.as_str()) || !facades.contains(id.as_str()))
            });
            let mut paths: Vec<String> = Vec::new();
            for file in modules.filter_map(|id| styles.dynamic.get(id.as_str())).flatten() {
                let path = relative_url(&args.chunk.filename, file);
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            if paths.is_empty() {
                continue;
            }
            let start = format!("__loadStyles({}).then(() => ", serde_json::to_string(&paths)?);
            code.append_right(span.start, start).map_err(|error| anyhow!(error))?;
            code.append_left(span.end, ")").map_err(|error| anyhow!(error))?;
        }
        if !code.has_changed() {
            return Ok(None);
        }
        // Functions are hoisted, so this does not move the code before it.
        code.append(LOAD_STYLES);
        let map = args.options.sourcemap.map(|_| {
            code.source_map(SourceMapOptions {
                include_content: false,
                source: args.chunk.filename.as_str().into(),
                hires: Hires::Boundary,
            })
        });
        let map = map.map_or(HookTransformOutputMap::Omitted, |map| {
            HookTransformOutputMap::Sourcemap(Box::new(map))
        });
        Ok(Some(HookRenderChunkOutput { code: code.to_string(), map }))
    }
}

impl StyleFiles {
    /// The files as Rolldown's outputs.
    pub(crate) fn outputs(&self) -> impl Iterator<Item = Output> {
        self.files.iter().map(|(path, code)| {
            Output::Asset(Arc::new(OutputAsset {
                names: vec![],
                original_file_names: vec![],
                filename: path.as_str().into(),
                source: StrOrBytes::Str(code.clone()),
            }))
        })
    }
}

/// Every `import("…")` in a chunk.
fn dynamic_imports(code: &str) -> Result<Vec<(Span, String)>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::mjs().with_jsx(true)).parse();
    if parsed.panicked {
        bail!("cannot parse a chunk to load its stylesheets");
    }
    let mut finder = DynamicImports::default();
    finder.visit_program(&parsed.program);
    Ok(finder.0)
}

#[derive(Default)]
struct DynamicImports(Vec<(Span, String)>);

impl<'a> Visit<'a> for DynamicImports {
    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        if let Expression::StringLiteral(source) = &import.source {
            self.0.push((import.span, source.value.to_string()));
        }
        walk::walk_import_expression(self, import);
    }
}

/// Records a stylesheet once when distinct groups produce the same path and content.
fn record_style(
    files: &mut Vec<(String, String)>,
    by_path: &mut HashMap<String, usize>,
    path: String,
    code: String,
) -> Result<()> {
    if let Some(&index) = by_path.get(&path) {
        if files[index].1 == code {
            return Ok(());
        }
        bail!("two stylesheets with different content share the path `{path}`");
    }
    by_path.insert(path.clone(), files.len());
    files.push((path, code));
    Ok(())
}

/// Fills in a template such as `[name]-[hash:6].css`.
fn render(template: &str, name: &str, hash: &str) -> String {
    let mut path = String::new();
    let mut rest = template;
    while let Some((before, (placeholder, after))) =
        rest.split_once('[').and_then(|(before, rest)| Some((before, rest.split_once(']')?)))
    {
        path.push_str(before);
        match placeholder
            .split_once(':')
            .map_or((placeholder, None), |(name, length)| (name, Some(length)))
        {
            ("name", _) => path.push_str(name),
            (_, length) => {
                let length = length.and_then(|length| length.parse().ok());
                path.push_str(hash.get(..length.unwrap_or(DEFAULT_HASH_LENGTH)).unwrap_or(hash));
            }
        }
        rest = after;
    }
    path + rest
}

fn hash(code: &str) -> String {
    Sha256::digest(code).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn directory(path: &str) -> &Path {
    Path::new(path).parent().unwrap_or(Path::new(""))
}

/// How the output file `from` refers to the output file `to`.
pub(crate) fn relative_url(from: &str, to: &str) -> String {
    let from: Vec<Component> = directory(from).components().collect();
    let to: Vec<Component> = Path::new(to).components().collect();
    let shared = from.iter().zip(&to).take_while(|(from, to)| from == to).count();
    let up = from[shared..].iter().map(|_| Component::ParentDir);
    let path: PathBuf = up.chain(to[shared..].iter().copied()).collect();
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_style_same_path_and_content_keeps_one_file() {
        // Arrange: a list that already recorded one stylesheet.
        let mut files = Vec::new();
        let mut by_path = HashMap::new();
        record_style(&mut files, &mut by_path, "chunk-abc.css".into(), ".a{color:red}".into())
            .unwrap();

        // Act: record the same path with identical content.
        let result =
            record_style(&mut files, &mut by_path, "chunk-abc.css".into(), ".a{color:red}".into());

        // Assert: no error and no duplicate file.
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(files, [("chunk-abc.css".into(), ".a{color:red}".into())]);
    }

    #[test]
    fn record_style_same_path_different_content_returns_error() {
        // Arrange: a list that already recorded one stylesheet.
        let mut files = Vec::new();
        let mut by_path = HashMap::new();
        record_style(&mut files, &mut by_path, "chunk-abc.css".into(), ".a{color:red}".into())
            .unwrap();

        // Act: record the same path with different content.
        let error =
            record_style(&mut files, &mut by_path, "chunk-abc.css".into(), ".a{color:blue}".into())
                .unwrap_err();

        // Assert: the collision is rejected with the path named.
        assert!(error.to_string().contains("chunk-abc.css"), "{error}");
    }
}
