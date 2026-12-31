//! Builds small projects on disk, links them in every form, and runs the result.

use rolldown_common::Output;
use rquickjs::{CatchResultExt, Context, Function, Module, Runtime};
use rules_rolldown::check::check;
use rules_rolldown::compile::{Purpose, compile_library, write_compiled};
use rules_rolldown::link::link;
use rules_rolldown::manifest::{Library, Mode};
use rules_rolldown::plugin::Registry;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use tempfile::TempDir;

/// The ways a build can supply first-party libraries to a link.
#[derive(Clone, Copy, Debug)]
pub enum Form {
    Raw,
    Prebundled,
}

pub const FORMS: [Form; 2] = [Form::Raw, Form::Prebundled];

pub struct Project {
    pub directory: TempDir,
    pub libraries: Vec<Value>,
    pub packages: Vec<Value>,
    pub bundle: Value,
    pub registry: Registry,
}

impl Project {
    /// A project whose bundle starts at `//app`.
    pub fn new() -> Project {
        Project {
            directory: tempfile::tempdir().unwrap(),
            libraries: Vec::new(),
            packages: Vec::new(),
            bundle: json!({"label": "//:bundle", "entries": {"app": {"library": "//app", "path": null}}}),
            registry: Registry::default(),
        }
    }

    pub fn root(&self) -> &Path {
        self.directory.path()
    }

    /// Adds a first-party library. `extra` overrides fields of its manifest.
    pub fn library(mut self, id: &str, files: &[(&str, &str)], extra: Value) -> Self {
        let srcs: serde_json::Map<_, _> =
            files.iter().map(|(path, _)| (path.to_string(), json!(path))).collect();
        self.write(files);
        let library = json!({"id": id, "srcs": srcs, "platforms": ["browser", "node"]});
        self.libraries.push(merge(library, extra));
        self
    }

    /// Adds an npm package whose files live in `npm/<key>/`.
    pub fn package(mut self, key: &str, files: &[(&str, &str)], deps: Value) -> Self {
        let directory = format!("npm/{key}");
        let files: Vec<_> =
            files.iter().map(|(path, code)| (format!("{directory}/{path}"), *code)).collect();
        self.write(&files.iter().map(|(path, code)| (path.as_str(), *code)).collect::<Vec<_>>());
        let name = &key[..key.rfind('@').unwrap()];
        self.packages.push(json!({"id": key, "name": name, "directory": directory, "deps": deps}));
        self
    }

    pub fn bundle(mut self, extra: Value) -> Self {
        self.bundle = merge(self.bundle, extra);
        self
    }

    pub fn write(&self, files: &[(&str, &str)]) {
        for (path, code) in files {
            let path = self.root().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, code).unwrap();
        }
    }

    pub fn link(&self, form: Form, mode: Mode) -> anyhow::Result<Vec<Output>> {
        let mut libraries = self.libraries.clone();
        for (index, library) in libraries.iter_mut().enumerate() {
            library.as_object_mut().unwrap().remove("keep_deps");
            if matches!(form, Form::Prebundled) {
                let out = format!("out/{index}");
                let purpose = Purpose::Link { sourcemap: true };
                let spec: Library = serde_json::from_value(library.clone())?;
                let compiled = compile_library(self.root(), &spec, mode, &self.registry, purpose)?;
                write_compiled(&compiled, &self.root().join(&out))?;
                library["compiled"] = json!(out);
            }
        }
        let fields =
            json!({"libraries": libraries, "packages": self.packages, "mode": mode.node_env()});
        let bundle = serde_json::from_value(merge(self.bundle.clone(), fields))?;
        Ok(link(self.root(), &bundle, &self.registry)?.outputs)
    }

    pub fn link_error(&self) -> String {
        format!("{:#}", self.link(Form::Raw, Mode::Production).unwrap_err())
    }

    /// Runs the bundle in every form, asserts the forms agree, and returns the values logged.
    pub fn run(&self, mode: Mode) -> Vec<String> {
        let [raw, prebundled] = FORMS.map(|form| execute(&self.link(form, mode).unwrap(), "app"));
        assert_eq!(raw, prebundled, "raw and prebundled builds behave differently");
        raw
    }

    pub fn check(&self, id: &str) -> anyhow::Result<()> {
        let library = self.libraries.iter().find(|library| library["id"] == id).unwrap();
        let direct: Vec<_> =
            library["deps"].as_object().into_iter().flat_map(|deps| deps.values()).collect();
        let deps = |specs: &[Value]| -> Vec<Value> {
            specs.iter().filter(|spec| direct.contains(&&spec["id"])).cloned().collect()
        };
        let spec = serde_json::from_value(json!({
            "library": library, "libraries": deps(&self.libraries), "packages": deps(&self.packages),
        }))?;
        check(self.root(), spec, &self.registry)
    }

    pub fn check_error(&self, id: &str) -> String {
        format!("{:#}", self.check(id).unwrap_err())
    }
}

fn merge(mut target: Value, extra: Value) -> Value {
    target.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    target
}

/// The text of the output file called `name`.
pub fn output(outputs: &[Output], name: &str) -> String {
    let output = outputs.iter().find(|output| output.filename() == name);
    let output = output.unwrap_or_else(|| {
        let names: Vec<_> = outputs.iter().map(|output| output.filename()).collect();
        panic!("no {name} in {names:?}")
    });
    String::from_utf8(output.content_as_bytes().to_vec()).unwrap()
}

/// Runs `<entry>.mjs` and returns what it passed to the global `log`.
pub fn execute(outputs: &[Output], entry: &str) -> Vec<String> {
    let logged = Rc::new(RefCell::new(Vec::new()));
    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    let modules = outputs.iter().filter(|output| output.filename().ends_with(".mjs"));
    let modules: Vec<_> = modules
        .map(|chunk| (chunk.filename().to_string(), output(outputs, chunk.filename())))
        .collect();
    let mut resolver = rquickjs::loader::BuiltinResolver::default();
    let mut loader = rquickjs::loader::BuiltinLoader::default();
    for (name, code) in &modules {
        resolver.add_module(name.as_str());
        loader.add_module(name.as_str(), code.as_str());
    }
    runtime.set_loader(resolver, loader);
    context.with(|ctx| {
        let sink = Rc::clone(&logged);
        let log = Function::new(ctx.clone(), move |value: String| sink.borrow_mut().push(value));
        ctx.globals().set("log", log.unwrap()).unwrap();
        let promise = Module::import(&ctx, format!("{entry}.mjs")).catch(&ctx).unwrap();
        promise.finish::<()>().catch(&ctx).unwrap();
    });
    drop(context);
    drop(runtime);
    Rc::try_unwrap(logged).unwrap().into_inner()
}
