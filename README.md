# rules-rolldown

Bazel and Buck2 rules that bundle TypeScript, JavaScript, CSS, and npm packages with
[Rolldown](https://rolldown.rs) and [Oxc](https://oxc.rs). There is no `node_modules` directory, and
nothing in the build runs Node.

```starlark
load("@rules_rolldown//bazel:defs.bzl", "rolldown_bundle", "rolldown_lib", "rolldown_test")

rolldown_lib(
    name = "ui",
    srcs = ["button.tsx", "button.css"],
    module_name = "@app/ui",
    exports = {".": "button.tsx"},
    prebundle = True,
    deps = ["//npm/react"],
)

rolldown_lib(
    name = "main",
    srcs = ["main.tsx"],
    deps = [":ui", "//npm/react", "//npm/react-dom"],
)

rolldown_bundle(name = "app", entry = ":main", minify = True)

rolldown_test(
    name = "ui_test",
    srcs = ["button.test.tsx"],
    associates = [":ui"],
    deps = ["//npm/react", "//npm/react-dom"],
)
```

[`examples/basic_app`](examples/basic_app) is a complete application, with both a `BUILD.bazel` and a
`BUCK` file.

## The main guarantee

**`prebundle` and `rolldown_dev` change how fast a build is, never what the program does.**

Each library is compiled one module at a time: `a.ts` becomes `a.mjs`, with its imports left exactly
as written. `prebundle = True` runs that step as a separate cached action. Otherwise the same code
runs in memory during the link. Rolldown therefore sees the same modules either way, and:

- State in a shared library exists once, even when several prebundled libraries use it.
- Side effects and stylesheets keep their import order, and `"use client"` stays in its module.
- Editing a dependency does not recompile the libraries that use it, because compiling a library
  reads only that library's files.
- White-box tests work with both kinds of library, since private modules are not merged away.

To check a program yourself, link it from sources with `--//bazel:force_raw` (written
`--@rules_rolldown//bazel:force_raw` from another repository), `-c rolldown.force_raw=true` in Buck2,
or `force_raw = True` on one target.

## Rules

| Rule | Purpose |
|---|---|
| `rolldown_lib` | Files that belong together: code, stylesheets, and assets. |
| `rolldown_bundle` | Links libraries into the directory `<name>.dist`. It has no sources of its own. |
| `rolldown_dev` | Serves a bundle from sources and reloads the page after edits. |
| `rolldown_test` | Runs `*.test.*` files. A test fails by throwing. |
| `rolldown_npm_lib` | One npm package. |
| `rolldown_cli` | A runner that includes your own Rust plugins. |
| `rolldown_toolchain` | Declares the runner, type checker, and Node.js runtime used by Buck2 rules across a workspace. |

### Libraries

Every build checks each library's imports. An import must come from `srcs` or `deps`, a dependency
must be used (or listed in `keep_deps`), and code for browsers may not import Node modules. The
check reads only the library's own files.

Without `exports`, dependents may import any file by relative path. With `exports`, only the listed
files are public. `module_name` gives the library an import name, such as `@app/ui/badge`.

### Type checking

`typecheck = True` on a library makes building it fail on type errors:

```starlark
rolldown_lib(
    name = "ui",
    srcs = ["button.tsx"],
    typecheck = True,
    types = ["//npm/scopes/types/react"],
    deps = ["//npm/react"],
)
```

- The checker is [tsrs](https://github.com/oxc-project/tsrs), a Rust port of the TypeScript 7 checker.
  It is built from source, separately from the runner, and only when a library asks for it.
- Imports follow the same rules as linking, so each library and package sees its own dependencies.
- `types` lists packages that contain only declarations, such as `@types/react`. They are never
  bundled.
- Checks are strict. Pass a dict of `compilerOptions` to change that:
  `typecheck = {"noUncheckedIndexedAccess": True}`.
- Only errors in the library's own files are reported. Turn it on for each library you want checked.
- Declare virtual modules, and other imports that plugins provide, in a `.d.ts` file in `srcs`.

The check is a separate action. It reads the sources of dependencies, so it runs again when they
change, but compiling and bundling stay cached as before.

### Static files

`static_files = {"game.wasm": ":game", "img/logo.webp": "logo.webp"}` copies files into a bundle
unchanged and serves them from `rolldown_dev`. A directory is copied with everything in it, and
`static_files = {".": "public"}` puts its contents at the top of the output. An `index.html` there is
the page itself. It loads entries by name, so give the bundle and dev targets the same one with
`entries = {"app": ":main"}`.
`plugin("html")` writes a page of its own, so use one or the other.

The dev server picks up edits to sources and checked-in static files by itself. After changing what a
generated file is made from, such as a game compiled to WebAssembly, build the dev target again; the
running server then switches to the new files.

`rolldown_dev` listens on this machine only. To reach it from another one, run
`bazel run //:dev -- --host 0.0.0.0 --port 8083`; anyone on the network can then load the app.

### Platform and mode

The bundle decides `platform` (`browser` or `node`), `mode` (`production` or `development`),
`target`, and constants in `define`. Mode sets `process.env.NODE_ENV` and the matching package
condition everywhere. A library works on both platforms unless it sets `platforms`, so one library
can serve a server-rendered bundle and a browser bundle. A `define` on a library wins over the
bundle's.

### Tests

| `env` | Runs in | Use it for |
|---|---|---|
| `happy-dom` (default) | Node with a simulated DOM | Components and most logic |
| `node` | Node | Server code |
| `browser` | A real headless browser | Layout, focus, canvas, `ResizeObserver` |

`screenshot = True` also saves a PNG to the test's outputs; it does not compare images. Browser tests
use `$ROLLDOWN_BROWSER` or `google-chrome`. Limit their cost with ordinary tags and timeouts.

`static_files` works as it does on a bundle. Browser tests fetch the files from `/`; Node tests read them
next to the test, with `new URL("game.wasm", import.meta.url)`.

A test may import private files of libraries in `associates`. Each library is linked in exactly one
form, so the test and the code under test always share state.

### Plugins

Plugins are Rust crates with a `register` function. A
[complete example](examples/basic_app/messages_plugin/lib.rs) is about a hundred lines.

- A **library plugin** (`rolldown_lib(plugins = [...])`) can provide, load, and transform modules, but
  only sees files that its library owns. The build fails if its patterns match none of them.
  `rolldown_test(plugins = [...])` does the same for the test's own files.
- A **bundle plugin** (`rolldown_bundle(plugins = [...])`, or `bundle_plugins` in `rolldown_test`) can
  add virtual modules and shape output files. It never loads or transforms library code. A library
  lists the virtual modules it expects in `bundle_imports`; no other library import reaches a bundle
  plugin.
- For tools that need the whole program, such as utility CSS or translations, the library side
  **collects** data from each module and the bundle side with the same name receives all of it.

Two plugins are built in: `plugin("banner", text = "…")` and `plugin("html", title = "…")`. Add
others with `rolldown_cli(plugins = ...)` and pass the result as `cli` in Bazel, or point
`[rolldown] toolchain` in `.buckconfig` at a `rolldown_toolchain` in Buck2.

## npm packages

Packages follow their own `package.json`: conditional `exports`, wildcard subpaths, `#imports`,
`browser`, `module`, `main`, and `sideEffects`, for both ESM and CommonJS. A package can only import
its own dependencies, so two versions of a package can coexist. If a bundle loads two copies of a
peer dependency such as `react`, the build fails and names both.

### A store of packages

`rolldown-npm` keeps packages as build targets, with no `package.json` and no JavaScript checked in.

```sh
bazel run @rules_rolldown//:npm -- add react react-dom @scope/name@^1.2 --dir npm
```

```text
npm/tarballs.json                  versions, URLs, and hashes
npm/react/BUILD.bazel              //npm/react, the default version
npm/react/19.1.0/BUILD.bazel       //npm/react/19.1.0
npm/scopes/scope/name/BUILD.bazel  //npm/scopes/scope/name, for @scope/name
```

Dependencies are added too, reusing versions that are already present, but only packages you name are
visible outside the store. Let Bazel download the tarballs in `MODULE.bazel`:

```starlark
npm = use_extension("@rules_rolldown//bazel:extensions.bzl", "npm")
npm.from_tarballs(file = "//npm:tarballs.json")
use_repo(npm, "npm_tarballs")
```

Each tarball is its own repository, so a build downloads only the packages it uses. The store can
live in a repository of its own and be used as `@my_packages//npm/react`.

### Existing npm repositories

If you already have a `pnpm-lock.yaml` (version 9) or `package-lock.json` (version 2 or 3), either
copy its packages into a store:

```sh
bazel run @rules_rolldown//:npm -- sync --lockfile pnpm-lock.yaml --dir npm
```

or keep the lockfile as the source of truth and skip the store:

```sh
bazel run @rules_rolldown//:npm -- lock pnpm-lock.yaml --out npm_lock.json
```

```starlark
npm.from_lockfile(lock = "//:npm_lock.json")
use_repo(npm, "npm")  # @npm//react, @npm//@scope/name
```

`npm_lock_test` fails when `npm_lock.json` is out of date. In Buck2, load the file and call
`npm_packages(lock)`.

To use a checked-out repository directly, point at its `package.json`:

```starlark
rolldown_npm_lib(
    name = "greeting",
    package_json = "third_party/greeting/package.json",
    srcs = glob(["third_party/greeting/**"]),
    deps = ["//npm/react"],
)
```

TypeScript sources work too. If `package.json` points at a `dist/` that is not checked in, name the
source instead: `exports = {".": "src/index.ts"}`.

To migrate a repository step by step:

1. Import its lockfile with `sync` or `lock`.
2. Declare the whole project as one `rolldown_npm_lib`, or one `rolldown_lib`, and bundle it.
3. Split out `rolldown_lib` targets where separate caching or ownership helps.
4. Delete `package.json` and the lockfile once the store is the only source of versions.

## Limits

- Types are checked only in libraries that set `typecheck`, not in `rolldown_test` sources.
- Assets are imported (`import logo from "./logo.svg"`). `new URL("./logo.svg", import.meta.url)` is
  left as written, so its file is not copied.
- With several entries or dynamic imports, shared chunks can run earlier than in the source order. Set
  `strict_execution_order = True` on the bundle to prevent that, at the cost of larger output.
- Each entry gets one stylesheet, which includes the CSS of code it loads on demand.
- `rolldown_dev` reloads the page; it does not replace modules in place.
- Web workers need a bundle of their own.
- Packages with native binaries are skipped when optional. Install scripts never run.

## Setup

**Bazel** 9 with Bzlmod: add `bazel_dep(name = "rules_rolldown", version = "0.3.0")`.

**Buck2:** add this repository as a cell named `rules_rolldown` alongside `third_party` (Rust
dependencies and shared toolchains) and `rules_blood` (with a `target_platform_detector_spec` entry),
then load `@rules_rolldown//:defs.bzl`. All Buck2 builds using `third_party`'s Rust toolchain require
`rules_blood` and Clang 16+ on `PATH` (or `[blood] cc = /path/to/clang`). `[rolldown] toolchain` and
target-based `[rolldown] node` values (such as `my_app//...` or `third_party//node:node`) must be
cell-qualified. `adapters_test`, `app_output_test`, and `store_test` run under `buck2 test //...`
only (not `bazel test //...`).

## Development

| Directory | Contents |
|---|---|
| `starlark/` | Logic shared by both build systems, using no build-system functions |
| `bazel/`, `buck2/` | Rules for each build system |
| `crates/graph/` | Libraries, packages, and import resolution, shared by the runner and the type checker |
| `crates/runner/` | Compiling, checking, linking, serving, and testing |
| `crates/typecheck/` | The type checker |
| `crates/npm/` | The `rolldown-npm` tool |
| `crates/plugins/` | Built-in plugins |

```sh
cargo test --manifest-path crates/Cargo.toml
cargo clippy --manifest-path crates/Cargo.toml --all-targets -- -D warnings
bazel test //...
buck2 build //examples/basic_app:app
```
