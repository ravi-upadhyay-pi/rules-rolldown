//! Runs tests again after edits, as `weld run :…_watch` does.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Lines};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use tempfile::TempDir;

/// A command that runs tests until it is dropped.
struct Watch {
    process: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Watch {
    fn start(command: &mut Command) -> Watch {
        let mut process = command.stdout(Stdio::piped()).spawn().unwrap();
        let lines = BufReader::new(process.stdout.take().unwrap()).lines();
        Watch { process, lines }
    }

    /// What is printed up to the end of the next run.
    fn next(&mut self) -> String {
        let mut printed = String::new();
        for line in self.lines.by_ref().map(Result::unwrap) {
            printed += &(line.clone() + "\n");
            if line.ends_with("waiting for changes") {
                break;
            }
        }
        printed
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
    }
}

/// A project with the test `code`, which imports `answer.ts`.
fn project(code: &str) -> TempDir {
    let project = tempfile::tempdir().unwrap();
    let spec = r#"{
        "label": "//:test",
        "entries": {"a.test": {"library": "//app", "path": "a.test.ts"}},
        "libraries": [{
            "id": "//app",
            "srcs": {"a.test.ts": "a.test.ts", "answer.ts": "answer.ts"},
            "exports": {".": "a.test.ts"},
            "platforms": ["node", "browser"]
        }],
        "platform": "node"
    }"#;
    edit(project.path(), "spec.json", spec);
    edit(project.path(), "a.test.ts", code);
    edit(project.path(), "answer.ts", "export const answer: number = 42;");
    project
}

/// Replaces a file at once, as editors do.
fn edit(project: &Path, file: &str, content: &str) {
    fs::write(project.join("edited"), content).unwrap();
    fs::rename(project.join("edited"), project.join(file)).unwrap();
}

fn watch(project: &TempDir, environment: &str) -> Watch {
    let path = |name: &str| fs::canonicalize(env::var(name).unwrap()).unwrap();
    let mut command = Command::new(path("RUNNER"));
    command.current_dir(project.path());
    command.args(["watch-tests", "--spec", "spec.json", "--env", environment, "--node"]);
    command.arg(path("NODE")).arg("--dom").arg(path("DOM"));
    if let Ok(browser) = env::var("ROLLDOWN_BROWSER") {
        command.arg("--browser").arg(browser);
    }
    Watch::start(&mut command)
}

const CODE: &str = "import { answer } from './answer';
if (answer !== 42) throw new Error(`answer is ${answer}`);";

#[test]
fn watch_runs_again_after_edits() {
    // Arrange: a passing test in every environment.
    let environments = ["node", "happy-dom", "browser"];
    let projects = environments.map(|_| project(CODE));

    for (environment, project) in environments.iter().zip(&projects) {
        // Act: break what it imports, then its syntax, and repair it.
        let mut watch = watch(project, environment);
        let first = watch.next();
        edit(project.path(), "answer.ts", "export const answer: number = 7;");
        let wrong = watch.next();
        edit(project.path(), "answer.ts", "export const answer = ;");
        let broken = watch.next();
        edit(project.path(), "answer.ts", "export const answer: number = 42;");
        let repaired = watch.next();

        // Assert: each run has the latest code.
        assert!(first.contains("passed"), "{environment}: {first}");
        assert!(wrong.contains("failed"), "{environment}: {wrong}");
        assert!(broken.contains("answer.ts") && broken.contains("nothing to run"), "{broken}");
        assert!(repaired.contains("passed"), "{environment}: {repaired}");
    }
}

#[test]
fn watch_stops_test_that_never_ends() {
    // Arrange: a test that waits forever.
    let environments = ["node", "happy-dom", "browser"];
    let code = "console.log('started'); setInterval(() => {}, 1000); await new Promise(() => {});";
    let projects = environments.map(|_| project(code));

    for (environment, project) in environments.iter().zip(&projects) {
        // Act: repair it while it runs.
        let mut watch = watch(project, environment);
        let started = watch.lines.by_ref().find(|line| line.as_ref().unwrap().contains("started"));
        edit(project.path(), "a.test.ts", CODE);
        let repaired = watch.next();

        // Assert: the new code ran without waiting for the old.
        assert!(started.is_some());
        assert!(repaired.contains("passed"), "{environment}: {repaired}");
    }
}

#[test]
fn watch_target_runs_every_file() {
    // Arrange: the target that comes with a test of two files.
    let command = fs::read_to_string(env::var("WATCH").unwrap()).unwrap();
    let mut words = command.split(' ');

    // Act: run it once.
    let printed = Watch::start(Command::new(words.next().unwrap()).args(words)).next();

    // Assert: both ran.
    assert!(printed.contains("2 of 2 tests passed"), "{printed}");
}
