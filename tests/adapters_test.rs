//! Checks that `starlark/` stays portable, so rules for any build system can load it.

use std::collections::HashSet;
use std::env;
use std::fs;

const PORTABLE_LABEL: &str = "//starlark:";
const QUOTES: [char; 2] = ['"', '\''];

/// Globals that only some build systems define.
const BUILD_SYSTEM_NAMES: &[&str] = &[
    "DefaultInfo",
    "ExternalRunnerTestInfo",
    "Label",
    "RunInfo",
    "ValidationInfo",
    "ValidationSpec",
    "actions",
    "analysis_test",
    "anon_rule",
    "attr",
    "attrs",
    "cmd_args",
    "depset",
    "dynamic_actions",
    "get_base_path",
    "get_cell_name",
    "glob",
    "host_info",
    "isinstance",
    "json",
    "module_extension",
    "native",
    "package_name",
    "provider",
    "provider_field",
    "read_config",
    "read_root_config",
    "repository_rule",
    "rule",
    "select",
    "transition",
    "transitive_set",
];

#[test]
fn find_problems_shared_files_returns_none() {
    // Arrange: every file in `starlark/`.
    let entries = fs::read_dir(env::var("STARLARK_SOURCES").unwrap()).unwrap();
    let paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();

    // Act: check each file.
    let problems: Vec<_> = paths
        .iter()
        .flat_map(|path| {
            find_problems(&path.display().to_string(), &fs::read_to_string(path).unwrap())
        })
        .collect();

    // Assert: there were files, and all of them are portable.
    assert!(!paths.is_empty());
    assert_eq!(problems, Vec::<String>::new());
}

#[test]
fn find_problems_build_system_global_reports_line() {
    // Arrange: mentions in a comment, a string, a member, and an argument name before a real use.
    let source = r#"# rule
x = "depset"
y = call(z.actions, attr = 1)
w = attrs
"#;

    // Act: check the source.
    let problems = find_problems("core.bzl", source);

    // Assert: only the real use is reported.
    assert_eq!(problems, ["core.bzl:4: `attrs` exists in only some build systems"]);
}

#[test]
fn find_problems_multiline_string_keeps_line_numbers() {
    // Arrange: a docstring with an escaped quote and a global's name, then a real use.
    let source = r#""""Uses \""" and
rule."""
x = read_root_config("a", "b")
"#;

    // Act: check the source.
    let problems = find_problems("core.bzl", source);

    // Assert: the docstring was skipped and its lines were counted.
    assert_eq!(problems, ["core.bzl:3: `read_root_config` exists in only some build systems"]);
}

#[test]
fn find_problems_outside_load_reports_label() {
    // Arrange: a portable load followed by loads of an adapter and of the prelude.
    let source = r#"load("//starlark:core.bzl", "a")
load("//rules:defs.bzl", "b")
load("@prelude//:rules.bzl", "c")
"#;

    // Act: check the source.
    let problems = find_problems("npm.bzl", source);

    // Assert: only the portable load is accepted.
    assert_eq!(
        problems,
        [
            "npm.bzl:2: `//rules:defs.bzl` is outside `//starlark:`",
            "npm.bzl:3: `@prelude//:rules.bzl` is outside `//starlark:`",
        ]
    );
}

#[test]
fn find_problems_build_system_builtins_reports_each() {
    // Arrange: a function that calls three build-system builtins.
    let source = r#"def f(value):
    package_name()
    return DefaultInfo() if isinstance(value, str) else None
"#;

    // Act: check the source.
    let problems = find_problems("core.bzl", source);

    // Assert: every call is reported.
    assert_eq!(
        problems,
        [
            "core.bzl:2: `package_name` exists in only some build systems",
            "core.bzl:3: `DefaultInfo` exists in only some build systems",
            "core.bzl:3: `isinstance` exists in only some build systems",
        ]
    );
}

#[test]
fn find_problems_other_load_functions_returns_none() {
    // Arrange: a method and a function called `load`, and a load whose label is not a literal.
    let source = r#"obj.load('a')
def load(x):
    return x
load(x)
"#;

    // Act: check the source.
    let problems = find_problems("core.bzl", source);

    // Assert: none of them loads a file from outside.
    assert_eq!(problems, Vec::<String>::new());
}

#[test]
fn find_problems_parameters_named_like_globals_returns_none() {
    // Arrange: parameters that shadow globals, after a default, a star, and a type.
    let source = r#"def f(rule):
    pass
def g(a = [1, 2], *attrs, b: int, **json):
    pass
h = lambda native, *, glob: 1
"#;

    // Act: check the source.
    let problems = find_problems("core.bzl", source);

    // Assert: naming a parameter uses no global.
    assert_eq!(problems, Vec::<String>::new());
}

#[test]
fn find_problems_parameter_default_reports_global() {
    // Arrange: parameters whose default and type use globals.
    let source = "def f(a = [1, attrs], b: provider):\n";

    // Act: check the source.
    let problems = find_problems("core.bzl", source);

    // Assert: only names of parameters are exempt.
    assert_eq!(
        problems,
        [
            "core.bzl:1: `attrs` exists in only some build systems",
            "core.bzl:1: `provider` exists in only some build systems",
        ]
    );
}

/// Describes each use of a build system's globals and each load from outside `starlark/`.
fn find_problems(path: &str, source: &str) -> Vec<String> {
    let tokens = tokenize(source);
    let text = |index: usize| tokens.get(index).map_or("", |(_, text)| *text);
    let parameters = parameter_positions(&tokens);
    let mut problems = Vec::new();
    for (index, (line, name)) in tokens.iter().enumerate() {
        let is_member = index > 0 && matches!(text(index - 1), "." | "def");
        let is_assigned = text(index + 1) == "=" && text(index + 2) != "=";
        let is_binding = is_member || is_assigned || parameters.contains(&index);
        if !is_binding && BUILD_SYSTEM_NAMES.contains(name) {
            problems.push(format!("{path}:{line}: `{name}` exists in only some build systems"));
        }
        let is_load = !is_member && *name == "load" && text(index + 1) == "(";
        let label = text(index + 2);
        let has_label = is_load && label.starts_with(QUOTES);
        let label = label.trim_matches(QUOTES);
        if has_label && !label.starts_with(PORTABLE_LABEL) {
            problems.push(format!("{path}:{line}: `{label}` is outside `{PORTABLE_LABEL}`"));
        }
    }
    problems
}

/// Positions of the parameter names of every `def` and `lambda`.
fn parameter_positions(tokens: &[(usize, &str)]) -> HashSet<usize> {
    let mut positions = HashSet::new();
    for (start, (_, keyword)) in tokens.iter().enumerate() {
        let (first, end) = match *keyword {
            "def" => (start + 3, ")"),
            "lambda" => (start + 1, ":"),
            _ => continue,
        };
        let mut depth = 0;
        let mut expects_name = true;
        for (position, (_, text)) in tokens.iter().enumerate().skip(first) {
            match *text {
                text if depth == 0 && text == end => break,
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                "," if depth == 0 => expects_name = true,
                "*" => {}
                _ => {
                    if expects_name {
                        positions.insert(position);
                    }
                    expects_name = false;
                }
            }
        }
    }
    positions
}

/// Splits `source` into names, strings, and symbols with their line numbers, dropping comments.
fn tokenize(source: &str) -> Vec<(usize, &str)> {
    let is_name = |character: char| character.is_alphanumeric() || character == '_';
    let mut tokens = Vec::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let length = match first {
            '#' => rest.find('\n').unwrap_or(rest.len()),
            '"' | '\'' => string_length(rest),
            _ if is_name(first) => rest.find(|next| !is_name(next)).unwrap_or(rest.len()),
            _ => first.len_utf8(),
        };
        if first != '#' && !first.is_whitespace() {
            let before = &source[..source.len() - rest.len()];
            tokens.push((before.matches('\n').count() + 1, &rest[..length]));
        }
        rest = &rest[length..];
    }
    tokens
}

/// Length of the string literal that `text` starts with, including its quotes.
fn string_length(text: &str) -> usize {
    let bytes = text.as_bytes();
    let is_triple = bytes.len() > 2 && bytes[1] == bytes[0] && bytes[2] == bytes[0];
    let quote = &bytes[..if is_triple { 3 } else { 1 }];
    let mut position = quote.len();
    while position < bytes.len() && !bytes[position..].starts_with(quote) {
        position += if bytes[position] == b'\\' { 2 } else { 1 };
    }
    (position + quote.len()).min(bytes.len())
}
