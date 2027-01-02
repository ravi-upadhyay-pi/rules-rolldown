//! Normalizes and validates JSON specs written by the native Weldlang rules.

use crate::manifest::{
    Bundle, CheckSpec, Library, TypecheckSpec, read_json, virtual_patterns_error,
};
use anyhow::{Context, Result, bail, ensure};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MODES: [&str; 2] = ["development", "production"];
const SCOPES: [&str; 3] = ["lib", "bundle", "both"];
const PLATFORMS: [&str; 3] = ["browser", "node", "neutral"];
const SOURCEMAPS: [&str; 3] = ["file", "inline", "hidden"];
const CODE_EXTENSIONS: [&str; 3] = [".js", ".mjs", ".cjs"];
const LIMIT_KEYS: [&str; 5] = [
    "min_size",
    "max_size",
    "min_module_size",
    "max_module_size",
    "min_share_count",
];
const EMIT_KEYS: [&str; 10] = [
    "jsx",
    "jsx_import_source",
    "jsx_factory",
    "jsx_fragment_factory",
    "experimental_decorators",
    "emit_decorator_metadata",
    "use_define_for_class_fields",
    "verbatim_module_syntax",
    "strict",
    "target",
];
const CHECK_KEYS: [&str; 6] = [
    "lib",
    "isolated_declarations",
    "no_unchecked_indexed_access",
    "exact_optional_property_types",
    "no_unchecked_side_effect_imports",
    "erasable_syntax_only",
];
const JSX_VALUES: [&str; 4] = ["react-jsx", "react-jsxdev", "react", "preserve"];

/// Reads and normalizes a `CheckSpec` emitted by the build rules.
pub fn read_check_spec(path: &Path) -> Result<CheckSpec> {
    let mut value: Value = read_json(path)?;
    let root = value.as_object_mut().context("check spec must be an object")?;
    let allow_node = root.get("allow_node_builtins").and_then(Value::as_bool).unwrap_or(false);
    if let Some(library) = root.get_mut("library").and_then(Value::as_object_mut) {
        normalize_library(library, Some("lib"))?;
    }
    normalize_libraries_and_packages(root, None)?;
    root.insert("allow_node_builtins".into(), Value::Bool(allow_node));
    decode(value, path)
}

/// Reads and normalizes a `Library` compile spec emitted by the build rules.
pub fn read_library_spec(path: &Path) -> Result<Library> {
    let mut value: Value = read_json(path)?;
    let root = value.as_object_mut().context("library spec must be an object")?;
    normalize_library(root, Some("lib"))?;
    decode(value, path)
}

/// Reads and normalizes a `Bundle` spec emitted by the build rules.
pub fn read_bundle_spec(path: &Path) -> Result<Bundle> {
    let mut value: Value = read_json(path)?;
    let root = value.as_object_mut().context("bundle spec must be an object")?;
    normalize_bundle(root)?;
    decode(value, path)
}

/// Reads and normalizes a `TypecheckSpec` emitted by the build rules.
pub fn read_typecheck_spec(path: &Path) -> Result<TypecheckSpec> {
    let mut value: Value = read_json(path)?;
    let root = value.as_object_mut().context("typecheck spec must be an object")?;
    let typings = collect_typings(root)?;
    normalize_libraries_and_packages(root, None)?;
    let target_id = root.get("library").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut platforms = Vec::new();
    if let Some(libraries) = root.get_mut("libraries").and_then(Value::as_array_mut) {
        for library in libraries {
            let Some(obj) = library.as_object_mut() else { continue };
            if obj.get("id").and_then(Value::as_str) != Some(target_id.as_str()) {
                continue;
            }
            if let Some(list) = obj.get("platforms").and_then(Value::as_array) {
                platforms = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
            }
            if let Some(srcs) = obj.get_mut("srcs").and_then(Value::as_object_mut) {
                for (logical, file) in &typings {
                    ensure!(
                        !srcs.contains_key(logical),
                        "{target_id}: duplicate `typings` path {logical:?}"
                    );
                    srcs.insert(logical.clone(), Value::String(file.clone()));
                }
            }
        }
    }
    if let Some(options) = root.remove("options").and_then(|v| v.as_object().cloned()) {
        root.insert("options".into(), Value::Object(normalize_check_options(options, &platforms)?));
    }
    decode(value, path)
}

/// URL base path used when serving a dev or prebuilt bundle.
pub fn dev_base(bundle: &Bundle) -> String {
    let Some(html) = bundle.plugins.iter().find(|plugin| plugin.name == "html") else {
        return "/".into();
    };
    let public_path =
        html.options.get("public_path").and_then(Value::as_str).unwrap_or("/");
    if public_path.contains("//") || !public_path.starts_with('/') {
        return "/".into();
    }
    format!("{}/", public_path.trim_end_matches('/'))
}

fn decode<T: DeserializeOwned>(value: Value, path: &Path) -> Result<T> {
    serde_json::from_value(value).with_context(|| format!("parsing {}", path.display()))
}

fn normalize_libraries_and_packages(root: &mut Map<String, Value>, phase: Option<&str>) -> Result<()> {
    let mut libraries = take_array(root, "libraries")?;
    let mut packages = take_array(root, "packages")?;
    if let Some(raw_all) = root.remove("all_libraries") {
        for item in raw_all.as_array().context("all_libraries must be a list")? {
            let is_pkg = item.as_object().is_some_and(|obj| {
                obj.contains_key("directory") || obj.contains_key("tree")
            });
            if is_pkg {
                packages.push(item.clone());
            } else {
                libraries.push(item.clone());
            }
        }
    }
    let mut seen_libs = BTreeSet::new();
    let mut out_libs = Vec::new();
    for mut item in libraries {
        let obj = item.as_object_mut().context("library entry must be an object")?;
        let id = obj.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if !seen_libs.insert(id) {
            continue;
        }
        normalize_library(obj, phase)?;
        out_libs.push(item);
    }
    let mut seen_pkgs: BTreeMap<String, Value> = BTreeMap::new();
    for mut item in packages {
        let obj = item.as_object_mut().context("package entry must be an object")?;
        normalize_npm_package(obj)?;
        let id = obj.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if let Some(prev) = seen_pkgs.get(&id) {
            ensure!(prev == &item, "conflicting npm package entries for {id:?}");
            continue;
        }
        seen_pkgs.insert(id, item);
    }
    root.insert("libraries".into(), Value::Array(out_libs));
    root.insert("packages".into(), Value::Array(seen_pkgs.into_values().collect()));
    Ok(())
}

fn normalize_npm_package(obj: &mut Map<String, Value>) -> Result<()> {
    if !obj.contains_key("id") && let Some(key) = obj.remove("key") {
        obj.insert("id".into(), key);
    }
    if !obj.contains_key("name") && let Some(name) = obj.remove("pkg_name") {
        obj.insert("name".into(), name);
    }
    if !obj.contains_key("directory") && let Some(tree) = obj.remove("tree") {
        obj.insert("directory".into(), tree);
    }
    let direct_deps = obj.remove("direct_deps");
    let has_deps = obj.get("deps").and_then(Value::as_object).is_some_and(|m| !m.is_empty());
    if !has_deps && let Some(Value::Array(links)) = direct_deps {
        let mut deps = Map::new();
        for link in links {
            let link = link.as_object().context("direct_deps entry must be an object")?;
            let name = str_field(link, "pkg_name")?;
            let key = str_field(link, "key")?;
            if let Some(prev) = deps.get(name).and_then(Value::as_str) {
                ensure!(prev == key, "conflicting direct dep {name:?}");
            }
            deps.insert(name.into(), Value::String(key.into()));
        }
        obj.insert("deps".into(), Value::Object(deps));
    }
    if let Some(dep_entries) = obj.remove("dep_entries") {
        let (deps, _) = collect_dep_entries(
            obj.get("id").and_then(Value::as_str).unwrap_or("<npm>"),
            "deps",
            dep_entries,
        )?;
        obj.insert("deps".into(), Value::Object(deps));
    }
    for extra in ["key", "pkg_name", "tree", "version", "bins", "all_packages", "sha256", "surface_only"] {
        obj.remove(extra);
    }
    Ok(())
}

fn normalize_library(obj: &mut Map<String, Value>, phase: Option<&str>) -> Result<()> {
    let owner = obj.get("id").and_then(Value::as_str).unwrap_or("<library>").to_string();
    let is_surface = obj.get("surface_only").and_then(Value::as_bool).unwrap_or(false);
    obj.remove("surface_only");
    if let Some(src_files) = obj.remove("src_files") {
        let srcs = collect_src_files(&owner, "srcs", src_files)?;
        obj.insert("srcs".into(), Value::Object(srcs));
    }
    if let Some(export_files) = obj.remove("export_files") {
        let srcs = obj.get("srcs").and_then(Value::as_object).context("missing srcs for exports")?;
        let exports = lower_export_files(&owner, srcs, export_files)?;
        obj.insert("exports".into(), exports);
    }
    if let Some(side_files) = obj.remove("side_effect_files") && !side_files.is_null() {
        let srcs = obj.get("srcs").and_then(Value::as_object).context("missing srcs")?;
        obj.insert("side_effects".into(), Value::Array(lower_side_effects(&owner, srcs, side_files)?));
    }
    let mut keep_deps: Vec<String> = obj
        .get("keep_deps")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    if let Some(dep_entries) = obj.remove("dep_entries") {
        let (deps, kept) = collect_dep_entries(&owner, "deps", dep_entries)?;
        obj.insert("deps".into(), Value::Object(deps));
        keep_deps.extend(kept);
    }
    if let Some(type_entries) = obj.remove("type_entries") {
        let (types, _) = collect_dep_entries(&owner, "types", type_entries)?;
        obj.insert("types".into(), Value::Object(types));
    }
    if !keep_deps.is_empty() {
        obj.insert("keep_deps".into(), Value::Array(keep_deps.into_iter().map(Value::String).collect()));
    }
    if let Some(raw_tsconfig) = obj.remove("tsconfig") {
        let merged = resolve_tsconfig(&owner, raw_tsconfig, obj.get("plugins"))?;
        obj.insert("tsconfig".into(), Value::Object(emit_options(&merged)));
    }
    if let Some(raw_plugins) = obj.remove("plugins") {
        let normalized = normalize_plugins(&owner, phase, raw_plugins)?;
        obj.insert("plugins".into(), Value::Array(normalized));
    }
    if obj.get("compiled").is_some_and(|v| !v.is_null()) {
        obj.remove("plugins");
    }
    if obj.get("compiled").is_some_and(Value::is_null) {
        obj.remove("compiled");
    }
    if is_surface {
        obj.remove("types");
        return Ok(());
    }
    if let Some(srcs) = obj.get("srcs").and_then(Value::as_object) {
        ensure!(!srcs.is_empty(), "{owner}: `srcs` is empty");
    }
    if let Some(platforms) = obj.get("platforms").and_then(Value::as_array) {
        ensure!(!platforms.is_empty(), "{owner}: `platforms` is empty");
        for platform in platforms {
            let name = platform.as_str().context("platform must be a string")?;
            ensure!(PLATFORMS.contains(&name), "{owner}: `platforms` got {name:?}");
        }
    }
    if let Some(imports) = obj.get("bundle_imports").and_then(Value::as_array) {
        let list: Vec<String> =
            imports.iter().filter_map(Value::as_str).map(str::to_string).collect();
        if let Some(err) = virtual_patterns_error("bundle_imports", &list) {
            bail!("{owner}: {err}");
        }
    }
    Ok(())
}

fn normalize_bundle(root: &mut Map<String, Value>) -> Result<()> {
    let label = root.get("label").and_then(Value::as_str).unwrap_or("<bundle>").to_string();
    let mode = root.get("mode").and_then(Value::as_str).unwrap_or("production").to_string();
    let platform = root.get("platform").and_then(Value::as_str).unwrap_or("browser").to_string();
    let format = root.get("format").and_then(Value::as_str).unwrap_or("esm").to_string();
    let dev = root.remove("dev").and_then(|v| v.as_bool()).unwrap_or(false);
    let discover_tests = root.remove("discover_tests").and_then(|v| v.as_bool()).unwrap_or(false);
    let owner_lib = root.remove("owner_library").and_then(|v| v.as_str().map(str::to_string));
    ensure!(PLATFORMS.contains(&platform.as_str()), "{label}: invalid platform {platform:?}");
    ensure!(MODES.contains(&mode.as_str()), "{label}: invalid mode {mode:?}");
    ensure!(["esm", "cjs", "iife"].contains(&format.as_str()), "{label}: invalid format {format:?}");
    let entry_names = root.remove("entry_names");
    let entry_libs = root.remove("entry_libs");
    normalize_libraries_and_packages(root, None)?;
    if let Some(libraries) = root.get_mut("libraries").and_then(Value::as_array_mut) {
        for library in libraries {
            if let Some(obj) = library.as_object_mut() {
                obj.remove("types");
            }
        }
    }
    let mut entries = match (entry_names, entry_libs) {
        (Some(Value::Array(names)), Some(Value::Array(libs))) => {
            ensure!(names.len() == libs.len(), "{label}: entry_names and entry_libs lengths differ");
            let mut map = Map::new();
            for (name, lib) in names.into_iter().zip(libs) {
                let name = name.as_str().context("entry name must be a string")?.to_string();
                let lib = lib.as_str().context("entry library must be a string")?.to_string();
                ensure!(is_output_path(&name), "{label}: entry name {name:?} is not an output path");
                ensure!(
                    map.insert(name.clone(), json!({"library": lib, "path": null})).is_none(),
                    "{label}: duplicate entry {name:?}"
                );
            }
            map
        }
        _ => root.get("entries").and_then(Value::as_object).cloned().unwrap_or_default(),
    };
    if discover_tests {
        let owner_id = owner_lib.context("discover_tests requires owner_library")?;
        let srcs = find_library_srcs(root, &owner_id)?;
        entries = discover_test_entries(&label, &owner_id, &srcs)?;
    }
    ensure!(!entries.is_empty(), "{label}: `entries` is empty");
    root.insert("entries".into(), Value::Object(entries.clone()));
    if let (Some(Value::Array(names)), Some(Value::Array(files))) =
        (root.remove("static_names"), root.get("static_files").cloned())
    {
        root.insert("static_files".into(), Value::Object(zip_map(names, Value::Array(files), &label, "static_files")?));
    }
    let static_files = root.get("static_files").and_then(Value::as_object).cloned().unwrap_or_default();
    for path in static_files.keys() {
        ensure!(path == "." || is_output_path(path), "{label}: invalid static file path {path:?}");
    }
    let mut plugins = match root.remove("plugins") {
        Some(raw) => normalize_plugins(&label, Some("bundle"), raw)?,
        None => Vec::new(),
    };
    let has_static_dirs_flag =
        root.remove("has_static_dirs").as_ref().and_then(Value::as_bool).unwrap_or(false);
    if dev {
        let has_static_dirs = has_static_dirs_flag
            || root.get("static_dirs").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
        apply_dev_plugins(&mut plugins, &label, &static_files, has_static_dirs);
    }
    root.insert("plugins".into(), Value::Array(plugins));
    let single_file = root.get("single_file").and_then(Value::as_bool).unwrap_or(false);
    let is_single = if single_file {
        Some("`single_file`")
    } else if format == "iife" {
        Some("`format = \"iife\"`")
    } else {
        None
    };
    if let Some(reason) = is_single {
        ensure!(entries.len() == 1, "{label}: {reason} puts all code in one file, got {} entries", entries.len());
    }
    normalize_output_fields(root, &label, &mode, &platform, &entries, is_single)?;
    Ok(())
}

fn normalize_output_fields(
    root: &mut Map<String, Value>,
    label: &str,
    mode: &str,
    platform: &str,
    entries: &Map<String, Value>,
    is_single: Option<&str>,
) -> Result<()> {
    let minify = match root.remove("minify") {
        None | Some(Value::Null) => Value::Bool(mode == "production"),
        Some(Value::Bool(b)) => Value::Bool(b),
        Some(Value::Object(obj)) => {
            let whitespace = obj.get("whitespace").and_then(Value::as_bool).unwrap_or(true);
            let legal = obj.get("legal_comments").and_then(Value::as_bool).unwrap_or(true);
            let compress = obj.get("compress").and_then(Value::as_bool).unwrap_or(true);
            let drop_console = obj.get("drop_console").and_then(Value::as_bool).unwrap_or(false);
            ensure!(legal || whitespace, "{label}: `legal_comments = false` needs `whitespace = true`");
            ensure!(!drop_console || compress, "{label}: `drop_console = true` needs `compress = true`");
            Value::Object(strip_nulls(obj))
        }
        Some(other) => bail!("{label}: invalid `minify` value {other}"),
    };
    root.insert("minify".into(), minify);
    let sourcemap = match root.remove("sourcemap") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Value::Null,
        Some(Value::Bool(true)) => Value::String("file".into()),
        Some(Value::String(s)) if SOURCEMAPS.contains(&s.as_str()) => Value::String(s),
        Some(other) => bail!("{label}: invalid `sourcemap` value {other}"),
    };
    root.insert("sourcemap".into(), sourcemap);
    let keep_names = root
        .remove("keep_names")
        .and_then(|v| v.as_bool())
        .unwrap_or(platform == "node");
    root.insert("keep_names".into(), Value::Bool(keep_names));
    let drop_entry_exports = match root.remove("entry_exports") {
        Some(Value::Bool(keep)) => !keep,
        _ => root
            .get("drop_entry_exports")
            .and_then(Value::as_bool)
            .unwrap_or(platform == "browser"),
    };
    root.insert("drop_entry_exports".into(), Value::Bool(drop_entry_exports));
    if let Some(raw_split) = root.remove("code_splitting") && !raw_split.is_null() {
        ensure!(is_single.is_none(), "{label}: {} conflicts with `code_splitting`", is_single.unwrap());
        let obj = raw_split.as_object().context("code_splitting must be an object")?;
        validate_code_splitting(label, obj)?;
        root.insert("code_splitting".into(), Value::Object(strip_nulls(obj.clone())));
    }
    match root.remove("filenames") {
        Some(Value::Object(obj)) => {
            validate_filenames(label, &obj, entries.len(), is_single)?;
            root.insert("filenames".into(), Value::Object(strip_nulls(obj)));
        }
        None | Some(Value::Null) => {
            root.insert("filenames".into(), Value::Object(Map::new()));
        }
        Some(other) => bail!("{label}: invalid `filenames` value {other}"),
    }
    Ok(())
}

fn normalize_plugins(owner: &str, phase: Option<&str>, raw: Value) -> Result<Vec<Value>> {
    let items = raw.as_array().context("plugins must be a list")?;
    let mut result = Vec::new();
    let mut seen_names = BTreeSet::new();
    let mut claims: Vec<(String, String)> = Vec::new();
    for item in items {
        let mut obj = item.as_object().context("plugin entry must be an object")?.clone();
        let name = str_field(&obj, "name")?.to_string();
        if let Some(scope) = obj.remove("scope").and_then(|v| v.as_str().map(str::to_string)) {
            ensure!(SCOPES.contains(&scope.as_str()), "{owner}: invalid scope {scope:?}");
            if let Some(phase) = phase {
                ensure!(
                    scope == phase || scope == "both",
                    "{owner}: plugin `{name}` has scope {scope:?}, cannot run in {phase:?}"
                );
            }
            let has_runtime = obj.get("has_runtime_deps").and_then(Value::as_bool).unwrap_or(false);
            let has_tsconfig = obj.get("tsconfig").is_some_and(|v| !v.is_null());
            ensure!(
                scope != "bundle" || (!has_runtime && !has_tsconfig),
                "{owner}: bundle-only plugin `{name}` cannot set `runtime_deps` or `tsconfig`"
            );
        }
        ensure!(seen_names.insert(name.clone()), "{owner}: two plugins are named `{name}`");
        let modes = obj.get("modes").and_then(Value::as_array).context("plugin modes missing")?;
        ensure!(!modes.is_empty(), "{owner}: plugin `{name}` has empty `modes`");
        for mode in modes {
            let m = mode.as_str().context("mode must be a string")?;
            ensure!(MODES.contains(&m), "{owner}: invalid mode {m:?}");
        }
        let virtuals: Vec<String> = obj
            .get("virtual_modules")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        if let Some(err) = virtual_patterns_error("virtual_modules", &virtuals) {
            bail!("{owner}: {err}");
        }
        for claim in &virtuals {
            for (other, other_owner) in &claims {
                ensure!(
                    !claims_overlap(claim, other),
                    "{owner}: plugins `{other_owner}` and `{name}` overlap on {claim:?}"
                );
            }
            claims.push((claim.clone(), name.clone()));
        }
        let mut options = obj
            .remove("options")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let mut inputs: Vec<Value> = obj
            .remove("inputs")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let resolved_templates = obj.remove("template_files").and_then(|v| v.as_array().cloned());
        if let Some(Value::Array(pages)) = obj.remove("pages") {
            let public_path = obj
                .remove("public_path")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "/".into());
            let (html_opts, templates) = build_html_options(&owner, &name, &public_path, pages, resolved_templates)?;
            options = html_opts;
            inputs.extend(templates);
        }
        if let (Some(Value::Array(names)), Some(Value::Array(files))) =
            (obj.remove("default_input_names"), obj.remove("default_input_files"))
        {
            let defaults = zip_map(names, Value::Array(files), owner, "default_inputs")?;
            for (key, file) in defaults {
                ensure!(
                    !options.contains_key(&key),
                    "{owner}: plugin `{name}` sets `{key}` in both `default_inputs` and `options`"
                );
                inputs.push(file.clone());
                options.insert(key, file);
            }
        }
        if let Some(Value::Object(defaults)) = obj.remove("default_inputs") {
            for (key, file) in defaults {
                ensure!(
                    !options.contains_key(&key),
                    "{owner}: plugin `{name}` sets `{key}` in both `default_inputs` and `options`"
                );
                inputs.push(file.clone());
                options.insert(key, file);
            }
        }
        let mut tools = obj.remove("tools").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        if let (Some(Value::Array(names)), Some(Value::Array(commands))) =
            (obj.remove("tool_names"), obj.remove("tool_commands"))
        {
            ensure!(names.len() == commands.len(), "{owner}: tool_names and tool_commands lengths differ");
            for (tool_name, cmd) in names.into_iter().zip(commands) {
                let tool_name = tool_name.as_str().context("tool name must be a string")?;
                ensure!(
                    tools.insert(tool_name.into(), cmd).is_none(),
                    "{owner}: duplicate tool {tool_name:?} in plugin `{name}`"
                );
            }
        }
        if let Some(Value::Array(tool_list)) = obj.remove("tool_list") {
            for entry in tool_list {
                let entry = entry.as_object().context("tool entry must be an object")?;
                let tool_name = str_field(entry, "name")?;
                let val = if let Some(cmd) = entry.get("command").filter(|v| !v.is_null()) {
                    cmd.clone()
                } else {
                    entry.get("file").cloned().context("tool entry missing command/file")?
                };
                ensure!(
                    tools.insert(tool_name.into(), val).is_none(),
                    "{owner}: duplicate tool {tool_name:?} in plugin `{name}`"
                );
            }
        }
        if let (Some(Value::Array(names)), Some(Value::Array(files))) =
            (obj.remove("tool_file_names"), obj.remove("tool_file_values"))
        {
            for (tool_name, file) in zip_map(names, Value::Array(files), owner, "tool_files")? {
                ensure!(
                    tools.insert(tool_name.clone(), file).is_none(),
                    "{owner}: duplicate tool {tool_name:?} in plugin `{name}`"
                );
            }
        }
        if let Some(Value::Object(tool_files)) = obj.remove("tool_files") {
            for (tool_name, file) in tool_files {
                ensure!(
                    tools.insert(tool_name.clone(), file).is_none(),
                    "{owner}: duplicate tool {tool_name:?} in plugin `{name}`"
                );
            }
        }
        obj.insert("options".into(), Value::Object(options));
        obj.insert("inputs".into(), Value::Array(inputs));
        obj.insert("tools".into(), Value::Object(tools));
        if obj.get("builtin").and_then(Value::as_bool).unwrap_or(false) {
            obj.remove("node");
        } else if obj.get("node").is_some_and(Value::is_null) {
            obj.remove("node");
        } else if let Some(Value::String(node)) = obj.get("node") {
            obj.insert("node".into(), Value::Array(vec![Value::String(node.clone())]));
        }
        for extra in ["builtin", "has_runtime_deps", "tsconfig", "public_path", "pages"] {
            obj.remove(extra);
        }
        result.push(Value::Object(obj));
    }
    Ok(result)
}

fn build_html_options(
    owner: &str,
    plugin: &str,
    public_path: &str,
    pages: Vec<Value>,
    resolved_templates: Option<Vec<Value>>,
) -> Result<(Map<String, Value>, Vec<Value>)> {
    ensure!(!pages.is_empty(), "{owner}: plugin `{plugin}` has empty `pages`");
    let mut page_map = Map::new();
    let mut templates = Vec::new();
    let mut resolved_iter = resolved_templates.map(IntoIterator::into_iter);
    let mut options = Map::new();
    for page in pages {
        let obj = page.as_object().context("html page must be an object")?;
        let path = str_field(obj, "path")?;
        ensure!(
            is_output_path(path) && path.ends_with(".html"),
            "{owner}: {path:?} is not an `.html` output path"
        );
        let title = obj.get("title").and_then(Value::as_str).unwrap_or("App");
        let mut entry = Map::new();
        entry.insert("title".into(), Value::String(title.into()));
        if let Some(Value::Array(entries)) = obj.get("entries") {
            ensure!(!entries.is_empty(), "{owner}: page {path:?} has empty `entries`");
            entry.insert("entries".into(), Value::Array(entries.clone()));
        }
        if let Some(raw_template) = obj.get("template").filter(|v| !v.is_null()) {
            let template = match resolved_iter.as_mut() {
                Some(iter) => iter.next().with_context(|| format!("{owner}: missing resolved template for {path:?}"))?,
                None => raw_template.clone(),
            };
            templates.push(template.clone());
            options.insert(path.into(), template);
        }
        ensure!(
            page_map.insert(path.into(), Value::Object(entry)).is_none(),
            "{owner}: duplicate html page {path:?}"
        );
    }
    if let Some(mut iter) = resolved_iter {
        ensure!(iter.next().is_none(), "{owner}: plugin `{plugin}` has extra resolved templates");
    }
    options.insert("public_path".into(), Value::String(public_path.into()));
    options.insert("pages".into(), Value::Object(page_map));
    Ok((options, templates))
}

fn apply_dev_plugins(
    plugins: &mut Vec<Value>,
    label: &str,
    static_files: &Map<String, Value>,
    has_static_dirs: bool,
) {
    if let Some(html) = plugins.iter_mut().find(|p| p.get("name").and_then(Value::as_str) == Some("html")) {
        if let Some(opts) = html.get_mut("options").and_then(Value::as_object_mut)
            && opts.get("public_path").and_then(Value::as_str).is_some_and(|p| p.contains("//"))
        {
            opts.insert("public_path".into(), Value::String("/".into()));
        }
        return;
    }
    if has_static_dirs || static_files.contains_key("index.html") || static_files.contains_key(".")
    {
        return;
    }
    plugins.push(json!({
        "name": "html",
        "modes": ["development"],
        "options": {
            "public_path": "/",
            "pages": { "index.html": { "title": label } }
        }
    }));
}

fn collect_src_files(owner: &str, field: &str, raw: Value) -> Result<Map<String, Value>> {
    let mut map = Map::new();
    for item in raw.as_array().context("src_files must be a list")? {
        let obj = item.as_object().context("src_files entry must be an object")?;
        let logical = owned_path(obj)?;
        let file = str_field(obj, "file")?.to_string();
        ensure!(
            map.insert(logical.clone(), Value::String(file)).is_none(),
            "{owner}: duplicate `{field}` path {logical:?}"
        );
    }
    Ok(map)
}

fn owned_path(obj: &Map<String, Value>) -> Result<String> {
    let repo = obj.get("repo").and_then(Value::as_str).unwrap_or_default();
    let pkg = obj.get("pkg").and_then(Value::as_str).unwrap_or_default();
    let short_path = str_field(obj, "short_path")?;
    let file = str_field(obj, "file")?;
    let path = if file.starts_with("weld-out/gen/") && !pkg.is_empty() {
        format!("{pkg}/{short_path}")
    } else {
        short_path.to_string()
    };
    Ok(if repo.is_empty() { path } else { format!("{repo}/{path}") })
}

fn lower_export_files(owner: &str, srcs: &Map<String, Value>, raw: Value) -> Result<Value> {
    let exports = raw.as_object().context("export_files must be an object")?;
    if exports.is_empty() {
        return Ok(Value::Null);
    }
    let mut lowered = Map::new();
    for (subpath, file) in exports {
        ensure!(
            subpath == "." || subpath.starts_with("./"),
            "{owner}: export {subpath:?} must be `.` or start with `./`"
        );
        ensure!(!subpath.contains('*'), "{owner}: export {subpath:?} cannot use wildcards");
        let file = file.as_str().context("export file must be a string")?;
        let matched = srcs
            .iter()
            .find(|(_, candidate)| candidate.as_str() == Some(file))
            .map(|(logical, _)| logical.clone())
            .with_context(|| format!("{owner}: export {subpath:?} points at {file:?}, not in `srcs`"))?;
        lowered.insert(subpath.clone(), Value::String(matched));
    }
    Ok(Value::Object(lowered))
}

fn lower_side_effects(owner: &str, srcs: &Map<String, Value>, raw: Value) -> Result<Vec<Value>> {
    let mut result = Vec::new();
    for item in raw.as_array().context("side_effect_files must be a list")? {
        let obj = item.as_object().context("side_effect_files entry must be an object")?;
        let logical = owned_path(obj)?;
        let file = str_field(obj, "file")?;
        match srcs.get(&logical).and_then(Value::as_str) {
            Some(existing) if existing == file => result.push(Value::String(logical)),
            Some(_) => bail!("{owner}: `side_effects` artifact mismatch for {logical:?}"),
            None => bail!("{owner}: `side_effects` lists {logical:?}, not in `srcs`"),
        }
    }
    Ok(result)
}

fn collect_dep_entries(owner: &str, field: &str, raw: Value) -> Result<(Map<String, Value>, Vec<String>)> {
    let mut by_id = BTreeMap::new();
    let mut kept = Vec::new();
    for item in raw.as_array().context("dep_entries must be a list")? {
        let obj = item.as_object().context("dep entry must be an object")?;
        let id = str_field(obj, "id")?.to_string();
        let name = obj.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        if obj.get("keep").and_then(Value::as_bool).unwrap_or(false) {
            kept.push(id.clone());
        }
        by_id.entry(id).or_insert(name);
    }
    let mut map = Map::new();
    for (id, name) in by_id {
        let key = if name.is_empty() { id.clone() } else { name };
        if let Some(prev) = map.get(&key).and_then(Value::as_str) {
            ensure!(prev == id, "{owner}: `{field}` has two libraries named {key:?}: {prev} and {id}");
        }
        map.insert(key, Value::String(id));
    }
    Ok((map, kept))
}

fn collect_typings(root: &mut Map<String, Value>) -> Result<Vec<(String, String)>> {
    let Some(raw) = root.remove("typings_list") else { return Ok(Vec::new()) };
    let mut result = Vec::new();
    for item in raw.as_array().context("typings_list must be a list")? {
        let obj = item.as_object().context("typings_list entry must be an object")?;
        let plugin = str_field(obj, "plugin")?;
        let short_path = str_field(obj, "short_path")?;
        let file = str_field(obj, "file")?;
        result.push((format!(".plugins/{plugin}/{short_path}"), file.into()));
    }
    Ok(result)
}

fn resolve_tsconfig(owner: &str, own: Value, plugins: Option<&Value>) -> Result<Map<String, Value>> {
    let base = if !own.is_null() {
        own.as_object().context("tsconfig must be an object")?.clone()
    } else if let Some(Value::Array(list)) = plugins {
        let mut chosen: Option<(String, Map<String, Value>)> = None;
        for plugin in list {
            let Some(obj) = plugin.as_object() else { continue };
            let Some(cfg) = obj.get("tsconfig").and_then(Value::as_object) else { continue };
            let name = obj.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            if let Some((prev_name, prev_cfg)) = &chosen {
                ensure!(
                    prev_cfg == cfg,
                    "{owner}: plugins `{prev_name}` and `{name}` provide different `tsconfig`s"
                );
            } else {
                chosen = Some((name, cfg.clone()));
            }
        }
        chosen.map(|(_, cfg)| cfg).unwrap_or_default()
    } else {
        Map::new()
    };
    validate_tsconfig(owner, &base)?;
    Ok(base)
}

fn validate_tsconfig(owner: &str, options: &Map<String, Value>) -> Result<()> {
    let jsx = options.get("jsx").and_then(Value::as_str).unwrap_or("react-jsx");
    ensure!(JSX_VALUES.contains(&jsx), "{owner}: invalid `jsx` {jsx:?}");
    if let Some(Value::Array(lib)) = options.get("lib") {
        ensure!(!lib.is_empty(), "{owner}: `lib` is empty");
    }
    if options.get("jsx_import_source").and_then(Value::as_str) == Some("") {
        bail!("{owner}: `jsx_import_source` is empty");
    }
    let has_factory = options.get("jsx_factory").is_some_and(|v| !v.is_null());
    if has_factory && !matches!(jsx, "react" | "preserve") {
        bail!("{owner}: `jsx_factory` needs `jsx = \"react\"` or `\"preserve\"`");
    }
    if options.get("jsx_import_source").is_some_and(|v| !v.is_null()) && jsx == "react" {
        bail!("{owner}: `jsx_import_source` has no effect with `jsx = \"react\"`");
    }
    if options.get("jsx_fragment_factory").is_some_and(|v| !v.is_null()) && !has_factory {
        bail!("{owner}: `jsx_fragment_factory` needs `jsx_factory`");
    }
    if options.get("emit_decorator_metadata").and_then(Value::as_bool).unwrap_or(false)
        && !options.get("experimental_decorators").and_then(Value::as_bool).unwrap_or(false)
    {
        bail!("{owner}: `emit_decorator_metadata` needs `experimental_decorators`");
    }
    let strict = options.get("strict").and_then(Value::as_bool).unwrap_or(true);
    if options.get("exact_optional_property_types").and_then(Value::as_bool).unwrap_or(false)
        && !strict
    {
        bail!("{owner}: `exact_optional_property_types` needs `strict`");
    }
    Ok(())
}

fn emit_options(options: &Map<String, Value>) -> Map<String, Value> {
    options
        .iter()
        .filter(|(key, val)| EMIT_KEYS.contains(&key.as_str()) && !val.is_null())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn normalize_check_options(options: Map<String, Value>, platforms: &[String]) -> Result<Map<String, Value>> {
    validate_tsconfig("<typecheck>", &options)?;
    let mut out: Map<String, Value> = options
        .into_iter()
        .filter(|(key, val)| CHECK_KEYS.contains(&key.as_str()) && !val.is_null())
        .collect();
    if !out.contains_key("lib") {
        let lib = if platforms == ["browser"] {
            vec!["esnext", "dom", "dom.iterable"]
        } else {
            vec!["esnext"]
        };
        out.insert("lib".into(), json!(lib));
    }
    Ok(out)
}

fn find_library_srcs(root: &Map<String, Value>, owner_id: &str) -> Result<Vec<String>> {
    let libraries = root.get("libraries").and_then(Value::as_array).context("missing libraries")?;
    for library in libraries {
        let Some(obj) = library.as_object() else { continue };
        if obj.get("id").and_then(Value::as_str) != Some(owner_id) {
            continue;
        }
        let srcs = obj.get("srcs").and_then(Value::as_object).context("missing owner srcs")?;
        return Ok(srcs.keys().cloned().collect());
    }
    bail!("missing owner library {owner_id:?}")
}

fn discover_test_entries(label: &str, owner_id: &str, srcs: &[String]) -> Result<Map<String, Value>> {
    let mut stems = BTreeMap::new();
    let mut basename_counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in srcs {
        let file_name = path.rsplit('/').next().unwrap_or(path);
        if !file_name.contains(".test.") {
            continue;
        }
        let stem = path.rsplit_once('.').map_or(path.as_str(), |(stem, _)| stem).to_string();
        ensure!(
            stems.insert(stem.clone(), path.clone()).is_none(),
            "{label}: duplicate test entry {stem:?}"
        );
        let base = stem.rsplit('/').next().unwrap_or(&stem).to_string();
        *basename_counts.entry(base).or_default() += 1;
    }
    ensure!(!stems.is_empty(), "{label}: no file in `srcs` is called `*.test.*`");
    let mut entries = Map::new();
    for (stem, path) in stems {
        let base = stem.rsplit('/').next().unwrap_or(&stem);
        let name = if basename_counts[base] == 1 { base.to_string() } else { stem };
        entries.insert(name, json!({"library": owner_id, "path": path}));
    }
    Ok(entries)
}

fn validate_code_splitting(label: &str, splitting: &Map<String, Value>) -> Result<()> {
    let groups = splitting.get("groups").and_then(Value::as_array).context("groups must be a list")?;
    ensure!(!groups.is_empty(), "{label}: `code_splitting` has no `groups`");
    let mut names = BTreeSet::new();
    for group in groups {
        let obj = group.as_object().context("chunk_group must be an object")?;
        let name = str_field(obj, "name")?;
        ensure!(
            is_output_path(name) && !name.contains('['),
            "{label}: invalid chunk group name {name:?}"
        );
        ensure!(names.insert(name), "{label}: duplicate chunk group {name:?}");
        if obj.get("entries_aware_merge_threshold").is_some_and(|v| !v.is_null())
            && !obj.get("entries_aware").and_then(Value::as_bool).unwrap_or(false)
        {
            bail!("{label}: chunk group {name:?}: `entries_aware_merge_threshold` needs `entries_aware`");
        }
        validate_limits(label, obj)?;
    }
    validate_limits(label, splitting)
}

fn validate_limits(label: &str, obj: &Map<String, Value>) -> Result<()> {
    for key in LIMIT_KEYS {
        if let Some(val) = obj.get(key).filter(|v| !v.is_null()) {
            ensure!(val.as_i64().is_some_and(|n| n >= 0), "{label}: `{key}` is negative");
        }
    }
    for kind in ["size", "module_size"] {
        let min = obj.get(&format!("min_{kind}")).and_then(Value::as_i64);
        let max = obj.get(&format!("max_{kind}")).and_then(Value::as_i64);
        if let (Some(min), Some(max)) = (min, max) {
            ensure!(min <= max, "{label}: `min_{kind}` is larger than `max_{kind}`");
        }
    }
    Ok(())
}

fn validate_filenames(
    label: &str,
    filenames: &Map<String, Value>,
    entry_count: usize,
    is_single: Option<&str>,
) -> Result<()> {
    if let Some(reason) = is_single
        && filenames.get("chunk").is_some_and(|v| !v.is_null())
    {
        bail!("{label}: {reason} conflicts with `filenames(chunk = ...)`");
    }
    for key in ["entry", "chunk", "asset", "stylesheet", "stylesheet_chunk"] {
        let Some(template) = filenames.get(key).and_then(Value::as_str) else { continue };
        ensure!(is_output_path(template), "{label}: `filenames({key} = {template:?})` is not an output path");
        let allowed = if key == "asset" { &["name", "hash", "ext", "extname"][..] } else { &["name", "hash"][..] };
        let placeholders: Vec<&str> = template
            .split('[')
            .skip(1)
            .filter_map(|part| part.split(']').next())
            .collect();
        for placeholder in &placeholders {
            let (base, length) = placeholder.split_once(':').unwrap_or((placeholder, ""));
            let valid = allowed.contains(&base)
                && (length.is_empty() || (base == "hash" && length.chars().all(|c| c.is_ascii_digit())));
            ensure!(valid, "{label}: invalid placeholder `[{placeholder}]` in `filenames({key})`");
        }
        let exts = match key {
            "asset" => &[""][..],
            "entry" | "chunk" => &CODE_EXTENSIONS[..],
            _ => &[".css"][..],
        };
        ensure!(exts.iter().any(|ext| template.ends_with(ext)), "{label}: invalid extension in `filenames({key})`");
        let has_hash = placeholders.iter().any(|p| p.starts_with("hash"));
        ensure!(key != "stylesheet_chunk" || has_hash, "{label}: `stylesheet_chunk` needs `[hash]`");
        let has_name = placeholders.contains(&"name") || has_hash;
        ensure!(
            has_name || (matches!(key, "entry" | "stylesheet") && entry_count <= 1),
            "{label}: `filenames({key})` needs `[name]` or `[hash]`"
        );
    }
    Ok(())
}

fn claims_overlap(first: &str, second: &str) -> bool {
    match (first.strip_suffix('*'), second.strip_suffix('*')) {
        (Some(a), Some(b)) => a.starts_with(b) || b.starts_with(a),
        (Some(a), None) => second.starts_with(a),
        (None, Some(b)) => first.starts_with(b),
        (None, None) => first == second,
    }
}

fn is_output_path(path: &str) -> bool {
    !path.contains('\\') && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

fn strip_nulls(obj: Map<String, Value>) -> Map<String, Value> {
    obj.into_iter().filter(|(_, v)| !v.is_null()).collect()
}

fn take_array(obj: &mut Map<String, Value>, key: &str) -> Result<Vec<Value>> {
    match obj.remove(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => bail!("{key} must be a list"),
    }
}

fn zip_map(names: Vec<Value>, values: Value, owner: &str, field: &str) -> Result<Map<String, Value>> {
    let vals = values.as_array().with_context(|| format!("{owner}: `{field}` must be a list"))?;
    ensure!(names.len() == vals.len(), "{owner}: `{field}` names and values lengths differ");
    let mut map = Map::new();
    for (name, val) in names.into_iter().zip(vals.iter().cloned()) {
        let key = name.as_str().with_context(|| format!("{owner}: `{field}` name must be a string"))?;
        ensure!(map.insert(key.into(), val).is_none(), "{owner}: duplicate `{field}` key {key:?}");
    }
    Ok(map)
}

fn str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a str> {
    obj.get(key).and_then(Value::as_str).with_context(|| format!("expected string `{key}`"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn read_bundle_spec_weld_fields_normalizes_entries_and_npm_packages() {
        // Arrange: a bundle spec using native Weldlang fields and NpmPackageEntry shape.
        let dir = tempdir().unwrap();
        let path = dir.path().join("bundle.json");
        fs::write(
            &path,
            json!({
                "label": "//app:bundle",
                "mode": "production",
                "platform": "browser",
                "format": "esm",
                "entry_names": ["app"],
                "entry_libs": ["//app:main"],
                "all_libraries": [
                    {
                        "id": "//app:main",
                        "name": "",
                        "src_files": [{"repo": "", "pkg": "app", "short_path": "app/main.ts", "file": "app/main.ts"}],
                        "export_files": {".": "app/main.ts"},
                        "dep_entries": [{"id": "react@19.3.1", "name": "react"}],
                        "platforms": ["browser"],
                        "plugins": []
                    },
                    {
                        "key": "react@19.3.1",
                        "pkg_name": "react",
                        "version": "19.3.1",
                        "tree": "weld-out/gen/x/react",
                        "direct_deps": [],
                        "bins": {}
                    }
                ],
                "plugins": [],
                "minify": null,
                "sourcemap": true
            })
            .to_string(),
        )
        .unwrap();

        // Act: read and normalize the spec.
        let bundle = read_bundle_spec(&path).unwrap();

        // Assert: entries, library srcs/exports/deps, npm package, and defaults match canonical form.
        assert_eq!(bundle.entries["app"].library, "//app:main");
        assert_eq!(bundle.libraries[0].srcs["app/main.ts"], Path::new("app/main.ts"));
        assert_eq!(bundle.libraries[0].exports.as_ref().unwrap()["."], "app/main.ts");
        assert_eq!(bundle.packages[0].id, "react@19.3.1");
        assert!(bundle.minify.is_enabled());
        assert!(bundle.drop_entry_exports);
    }

    #[test]
    fn discover_test_entries_duplicate_basenames_uses_full_stems() {
        // Arrange: two test files sharing the basename `a.test.ts` and one unique file.
        let srcs = vec![
            "one/a.test.ts".into(),
            "two/a.test.tsx".into(),
            "unique.test.ts".into(),
            "helper.ts".into(),
        ];

        // Act: discover entries.
        let entries = discover_test_entries("//t:test", "//t:test", &srcs).unwrap();

        // Assert: colliding basenames keep full stems while unique names stay short.
        let keys: Vec<&str> = entries.keys().map(String::as_str).collect();
        assert_eq!(keys, ["one/a.test", "two/a.test", "unique.test"]);
    }

    #[test]
    fn dev_base_external_public_path_falls_back_to_root() {
        // Arrange: a dev spec whose html plugin targets an external CDN origin.
        let dir = tempdir().unwrap();
        let path = dir.path().join("dev.json");
        fs::write(
            &path,
            json!({
                "label": "//app:dev",
                "mode": "development",
                "platform": "browser",
                "dev": true,
                "entry_names": ["app"],
                "entry_libs": ["//app:main"],
                "libraries": [{"id": "//app:main", "srcs": {"a.ts": "a.ts"}, "platforms": ["browser"]}],
                "plugins": [{
                    "name": "html",
                    "scope": "bundle",
                    "builtin": true,
                    "modes": ["development", "production"],
                    "public_path": "https://cdn.example.com/static",
                    "pages": [{"path": "index.html", "title": "App"}]
                }]
            })
            .to_string(),
        )
        .unwrap();

        // Act: read the dev spec and compute the local server base path.
        let bundle = read_bundle_spec(&path).unwrap();

        // Assert: the CDN URL was rewritten to `/`.
        assert_eq!(dev_base(&bundle), "/");
    }
}
