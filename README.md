# rules-rolldown

Buck2 rules that bundle TypeScript, JavaScript, CSS, and npm packages with
[Rolldown](https://rolldown.rs) and [Oxc](https://oxc.rs). There is no `node_modules` directory, and
nothing in the build runs Node unless a plugin of yours does.

```starlark
load("@rules_rolldown//:defs.bzl", "rolldown_bundle", "rolldown_lib", "rolldown_test")

rolldown_lib(
    name = "ui",
    srcs = ["button.tsx", "button.css"],
    module_name = "@app/ui",
    exports = {".": "button.tsx"},
    prebundle = True,
    types = ["//npm/scopes/types/react/19.1.0:react"],
    deps = ["//npm/react/19.1.0:react"],
)

rolldown_lib(
    name = "main",
    srcs = ["main.tsx"],
    platforms = ["browser"],
    types = ["//npm/scopes/types/react-dom/19.1.0:react-dom"],
    deps = [":ui", "//npm/react/19.1.0:react", "//npm/react-dom/19.1.0:react-dom"],
)

rolldown_bundle(name = "app", entry = ":main")

rolldown_test(
    name = "ui_test",
    srcs = ["button.test.tsx"],
    associates = [":ui"],
    types = ["//npm/scopes/types/react-dom/19.1.0:react-dom"],
    deps = ["//npm/react/19.1.0:react", "//npm/react-dom/19.1.0:react-dom"],
)
```

[`examples/basic_app`](examples/basic_app) is a complete application.

## The main guarantee

**`prebundle` changes how fast a build is, never what the program does.**

Each library is compiled one module at a time: `a.tsx` becomes `a.mjs`, with its imports left exactly
as written. TypeScript without JSX that needs no options of its library stays as it is, because
Rolldown then replaces `enum` members with their values across files. `prebundle = True` runs that step as a separate cached action. Otherwise the same code
runs in memory during the link. Rolldown therefore sees the same modules either way, and:

- State in a shared library exists once, even when several prebundled libraries use it.
- Side effects and stylesheets keep their import order, and `"use client"` stays in its module.
- Editing a dependency does not recompile the libraries that use it, because compiling a library
  reads only that library's files.
- White-box tests work with both kinds of library, since private modules are not merged away.

To check a program yourself, link it from sources with `-c rolldown.force_raw=true`, or with
`force_raw = True` on one target.

## Rules

| Rule | Purpose |
|---|---|
| `rolldown_lib` | Files that belong together: code, stylesheets, and assets. |
| `rolldown_bundle` | Links libraries into a directory, and serves it during development. It has no sources of its own. |
| `rolldown_test` | Runs `*.test.*` files. A test fails by throwing. |
| `rolldown_npm_lib` | One npm package. |
| `rolldown_plugin` | A Rust plugin that libraries and bundles attach. |
| `html_plugin`, `banner_plugin` | The built-in plugins. |
| `rolldown_runner` | A runner that includes your own plugins. |
| `rolldown_toolchain` | Declares the plugins, type checker, Node.js runtime, and defaults used by the rules across a workspace. |
| `tsconfig` | TypeScript compiler options shared by libraries and tests. |

### Libraries

Every build checks each library's imports. An import must come from `srcs` or `deps`, a dependency
must be used (or listed in `keep_deps`), and code for browsers may not import Node modules. Imports
that only name types must come from `deps` or `types`, even with `typecheck = False`. The check reads
only the library's own files, after its plugins changed them.

Without `exports`, dependents may import any file by relative path. With `exports`, only the listed
files are public. `module_name` gives the library an import name, such as `@app/ui/badge`.

Assets are imported from code. A `*.module.css` file exports its class names, and any other
stylesheet exports nothing: `import styles from "./box.module.css"`, but `import "./reset.css"`.

### Compiler options

`tsconfig` targets replace `tsconfig.json`. Compiling and type checking read the same options, so
they cannot disagree about JSX, decorators, or class fields:

```starlark
load("@rules_rolldown//:defs.bzl", "rolldown_lib", "tsconfig")

tsconfig(
    name = "base",
    no_unchecked_indexed_access = True,
)

tsconfig(
    name = "preact",
    extends = ":base",
    jsx = "react",
    jsx_factory = "h",
    jsx_fragment_factory = "Fragment",
)

rolldown_lib(
    name = "widget",
    srcs = ["widget.tsx"],
    tsconfig = ":preact",
    deps = ["//npm/preact/10.0.0:preact"],
)
```

| Option | Default |
|---|---|
| `jsx` | `react-jsx`; or `react-jsxdev`, `react`, `preserve` |
| `jsx_import_source`, `jsx_factory`, `jsx_fragment_factory` | React's |
| `experimental_decorators`, `emit_decorator_metadata` | Off |
| `use_define_for_class_fields` | On, unless `target` is older than `es2022` |
| `verbatim_module_syntax`, `isolated_declarations` | Off |
| `strict`, `no_unchecked_side_effect_imports` | On |
| `no_unchecked_indexed_access`, `exact_optional_property_types`, `erasable_syntax_only` | Off |
| `lib` | `esnext`, plus `dom` and `dom.iterable` for `platforms = ["browser"]` |
| `target` | `esnext`; a bundle's own `target` applies to all of its code |

`extends` takes another `tsconfig`, whose options apply unless they are set again. The build decides
how modules are found and where output goes, so there are no options such as `module` or `paths`.
With `jsx = "preserve"`, elements stay in the output for another tool to compile.

### Type checking

Building a library or test fails on type errors in its own files:

```starlark
rolldown_lib(
    name = "ui",
    srcs = ["button.tsx"],
    types = ["//npm/scopes/types/react/19.1.0:react"],
    deps = ["//npm/react/19.1.0:react"],
)
```

- The checker is [tsrs](https://github.com/oxc-project/tsrs), a Rust port of the TypeScript 7 checker.
  It is built from source, separately from the runner, and only when something is checked.
- Imports follow the same rules as linking, so each library and package sees its own dependencies.
- `types` lists packages that contain only declarations, such as `@types/react`. They are never
  bundled.
- Only code for `platforms = ["browser"]` sees `window` and `document`. For other code that uses them,
  set `lib` in its `tsconfig`.
- `typecheck = False` turns checking off for one target. `default_typecheck` and `default_tsconfig` on
  the `rolldown_toolchain` set the defaults of a workspace.
- Declare virtual modules, and other things that plugins provide, in the `typings` of the plugin.

The check is a separate action. It reads the sources of dependencies, so it runs again when they
change, but compiling and bundling stay cached as before.

### Static files

`static_files = {"game.wasm": ":game", "img/logo.webp": "logo.webp"}` copies files into a bundle
unchanged. A directory is copied with everything in it, and `static_files = {".": "public"}` puts its
contents at the top of the output. An `index.html` there is the page itself. `html_plugin` writes a page
of its own, so use one or the other.

### Development servers

A `rolldown_bundle` for browsers comes with two servers. Run them from the project root:

| Target | What it serves |
|---|---|
| `buck2 run //:app_dev` | The bundle as it was built. It uses prebundled libraries and never changes. |
| `buck2 run //:app_dev_watch` | The bundle from sources. It links again after an edit, doing only the work that the edit needs, and updates open pages. |

Both use `mode = "development"`, without `minify` and with source maps. Everything else is as in the
bundle. If the bundle has no page, they add one that loads every entry.

- `/admin` leads to `/admin/`, which is `admin/index.html`. Paths that name no file, such as `/users/7`,
  get the nearest `index.html`, so client-side routes work.
- Files are served from the `public_path` of `html_plugin`, or from `/` if it is on another host.
- `:app_dev_watch` shows errors over the page and keeps the last good files until the code works again.
  It can also start with broken code.
- It watches sources, the files of npm packages that the bundle loads, static files, and
  `default_inputs` of plugins. After changing a generated file's inputs or a local `rolldown_npm_lib`
  package's `package_json`/`srcs`, build `:app_dev_watch` again; the running server then switches to
  the new copied files.

An edit reloads the pages that are open, except where code says that it can go on. Stylesheets are always
replaced without that. In a bundle with `format = "esm"`, a module can accept edits:

```ts
import { render } from "./view";

render();
// Gets the new version of the import; this module and the page keep their state.
import.meta.hot?.accept("./view", (latest) => latest.render());
```

`accept()` without an import runs the module itself again, `dispose(callback)` cleans up before that, and
`data` hands values on to the next run. Everywhere else `import.meta.hot` is `undefined`. For its types,
add `types = ["@rules_rolldown//hot_types:hot_types"]`.

While `:app_dev_watch` runs, unused code stays in the bundle, as an edit could start to use it.

They listen on this machine only. To reach one from another machine, run
`buck2 run //:app_dev -- --host 0.0.0.0 --port 8083`; anyone on the network can then load the app.
The default port is 4173.

### Platform and mode

The bundle decides `platform` (`browser`, `node`, or `neutral`), `mode` (`production` or `development`),
`target`, and constants in `define`. Mode sets `process.env.NODE_ENV` and the matching package
condition everywhere. A library works on every platform unless it sets `platforms`, so one library
can serve a server-rendered bundle and a browser bundle. `neutral` means any JavaScript runtime: such
a library can be part of every bundle, and such a bundle assumes neither a browser nor Node. A
`define` on a library wins over the bundle's.

### Output

Production bundles are minified. `minify = False` leaves the code readable and still removes what
cannot run. Bundles for browsers drop exports of their entries that nothing in the bundle uses; set
`entry_exports = True` if other code imports the bundle. Bundles for Node keep the `name` of
functions and classes, which `keep_names` decides elsewhere.

```starlark
load(
    "@rules_rolldown//:defs.bzl",
    "chunk_group",
    "code_splitting",
    "filenames",
    "minify_options",
    "rolldown_bundle",
)

rolldown_bundle(
    name = "app",
    entry = ":main",
    code_splitting = code_splitting([
        chunk_group("vendor", packages = ["react", "react-dom"]),
        chunk_group("charts", files = ["charts/**"], min_size = 20000),
    ]),
    filenames = filenames(entry = "js/[name].js", chunk = "js/[name]-[hash].js"),
    minify = minify_options(drop_console = True, drop_labels = ["DEV"]),
    sourcemap = "hidden",
)
```

| Attribute | Purpose |
|---|---|
| `minify_options(...)` | Turns off steps, removes `console` calls, labels, legal comments, or unused calls of functions you name as pure. |
| `code_splitting(...)` | Puts packages and files, given as globs, into chunks of their own, with limits on size and sharing. |
| `filenames(...)` | Templates for entries, chunks, assets, and stylesheets with `[name]` and `[hash]`. |
| `sourcemap` | `True` or `file` for `.map` files, `inline`, or `hidden` for `.map` files that the code does not link to. |
| `single_file` | Inlines dynamic imports. |
| `url_assets` | Copies the files in `new URL("./game.wasm", import.meta.url)`, which are otherwise left as written. URLs of `static_files` stay, and need code at the top of the output. |
| `lazy_barrel` | Skips unused parts of modules that only export from others and have no side effects. |
| `fail_on_warnings` | Makes Rolldown's warnings errors. Buck2 shows warnings of successful actions with `-v 2,stderr`. |

Files with known names are targets too, such as `:app[js/app.js]`, and `:app[index.html]` with
`html_plugin`. Stylesheets are only written for entries that have styles, which the build knows after
linking. With `stable_stylesheets = True` every entry has one, empty if need be, and `:app[app.css]` is
a target.
Source maps name files by cell and package, such as `<cell>/ui/button.tsx` and
`node_modules/react/index.js`, so they are the same on every machine.

SVG files with the module type `dataurl` become text where that is shorter than Base64. Such a URL is
safe in `url()` with and without quotes.

### Stylesheets

Each entry has a stylesheet with its name, such as `app.css`, whose rules are in the order in which the
modules that import them run. In bundles for browsers with `format = "esm"`:

- `import("./dialog")` loads the stylesheets that the page lacks before the code runs.
- Stylesheets that several entries use are in files of their own. `app.css` then imports all files in
  order, so a page only needs that one. `html_plugin` links the files directly, which is faster.

Other bundles, and those with `single_file`, put everything in the entry's stylesheet. Rules are never
written twice or reordered. URLs in stylesheets are relative to the file they end up in.

`minify` also applies to CSS. The bundle's `target`, an edition such as `es2020` or browsers such as
`chrome100,safari16`, decides which features are lowered and which prefixes are added, also without
`minify`.

### Pages

`html_plugin` writes an `index.html` that loads every entry, or the pages you describe:

```starlark
html_plugin(
    name = "html",
    pages = {
        "index.html": html_page(title = "Shop", entries = ["app"]),
        "admin/index.html": html_page(title = "Admin", entries = ["admin"], template = "admin.html"),
    },
    public_path = "/static/",
)
```

URLs start with `public_path`, which is `/` by default, so they work on pages of any depth and with
client-side routes. `./` makes them relative to each page instead. Pages preload the chunks that their
entries import. With `format = "iife"` they load a deferred script instead of a module.

### Tests

| `env` | Runs in | Use it for |
|---|---|---|
| `happy-dom` (default) | Node with a simulated DOM | Components and most logic |
| `node` | Node | Server code |
| `browser` | A real headless browser | Layout, focus, canvas, `ResizeObserver` |

A test passes when its module finishes loading. It fails if the module throws, or if nothing handles
an error or a rejected promise. Imports and types are checked as in a library. Each `*.test.*` file runs
by its name, such as `button.test` for `ui/button.test.tsx`, and stacks name the original files and
lines in every environment.

- With `happy-dom`, all files of a test run in one process, each with a window and a JavaScript context
  of its own. Stylesheets apply.
- In a `browser`, `console` messages appear in the test's output. `screenshot = True` also saves a PNG
  when the test is over and prints its path; it does not compare images. The browser is
  `$ROLLDOWN_BROWSER` or `google-chrome`.
- `omit_css = True` leaves out stylesheets. Class names of `*.module.css` files stay.

`static_files` works as it does on a bundle. With `happy-dom` and in browsers, `fetch("/game.wasm")` gets
the files. Node reads them next to the test, with `new URL("game.wasm", import.meta.url)`.

`buck2 run //:ui_test_watch` runs the tests of `:ui_test` again after every edit, and stops a run whose
code is outdated. Add `-- button.test` to run only some files. It links from sources, and leaves checking
imports and types to `buck2 test`.

A test may import private files of libraries in `associates`. Each library is linked in exactly one
form, so the test and the code under test always share state.

### Plugins

A `rolldown_plugin` is a Rust crate and what it needs from the build. Attach it with `plugins`, and
add it to the `rolldown_toolchain` that `[rolldown] toolchain` in `.buckconfig` names, which links
all plugins into one runner:

```starlark
load(
    "@rules_rolldown//:defs.bzl",
    "html_plugin",
    "rolldown_bundle",
    "rolldown_lib",
    "rolldown_plugin",
    "rolldown_toolchain",
)

rolldown_plugin(
    name = "messages",
    srcs = ["messages_plugin.rs"],
    scope = "both",
    typings = ["messages.d.ts"],
    virtual_modules = ["virtual:messages"],
)

rolldown_toolchain(
    name = "toolchain",
    plugins = [":messages", "@solid//:plugin"],
    visibility = ["PUBLIC"],
)

rolldown_lib(
    name = "main",
    srcs = ["main.ts"],
    bundle_imports = ["virtual:messages"],
    plugins = [":messages"],
)

html_plugin(name = "html", title = "My app")

rolldown_bundle(name = "app", entry = ":main", plugins = [":html", ":messages"])
```

The crate has a `register` function; a [complete example](examples/basic_app/messages_plugin/lib.rs)
is about a hundred lines. `rules_rolldown//:plugin_sdk`, `anyhow`, `serde`, and `serde_json` are
always among its dependencies. `impl` takes an existing `rust_library` instead of `srcs`.

`scope` says what a plugin changes:

- `lib` (the default): the files of a library. It can provide, load, and transform modules, but only
  sees files that its library owns. The build fails if its patterns match none of them.
- `bundle`: the output. It can add virtual modules and shape output files, and never loads or
  transforms the code of libraries and packages.
- `both`: for tools that need the whole program, such as utility CSS or translations. The library
  side **collects** data from each module, and the bundle side with the same name receives all of it.

A `rolldown_test` applies each plugin to its own files, to its bundle, or to both, by the same rule.

| Attribute | Purpose |
|---|---|
| `virtual_modules` | The modules that the plugin provides, such as `virtual:icons/*`. It is not asked about any others. |
| `typings` | `.d.ts` files for type checking targets that attach the plugin. Other targets do not see them. |
| `tsconfig` | Compiler options of libraries and tests that attach the plugin and set none. |
| `runtime_deps` | npm packages that the plugin's output imports, added to `deps` where it is attached. |
| `tools` | Programs that the plugin runs, found with `ctx.tool("name")`. `ctx.node()` is the toolchain's Node.js. |
| `options`, `default_inputs` | Values and files that the plugin receives as its options. |
| `modes` | `development`, `production`, or both. |

`runtime_deps` takes npm packages, checked in or downloaded, but no `rolldown_lib`: that would need the
runner that the plugin is part of.

Bundle plugins implement the output hooks of Rolldown. Their banners and footers are added after
minifying, so comments stay. Two plugins cannot emit or write files with the same name.

A library lists the virtual modules it expects from the bundle in `bundle_imports`; no other import
of a library, and none of an npm package, reaches a bundle plugin.

Two plugins are built in: `banner_plugin(name = ..., text = "…")` and
`html_plugin(name = ..., title = "…")`. Targets with no others use a separate stock runner, so
changing your own plugins does not rebuild them. A bundle also needs your runner if it links
libraries with your plugins from sources. To use another runner for one target, declare a
`rolldown_runner(name = ..., plugins = [...])` and set `runner` on that target.

## npm packages

Packages follow their own `package.json`: conditional `exports`, wildcard subpaths, `#imports`,
`browser`, `module`, `main`, and `sideEffects`, for both ESM and CommonJS. A package can only import
its own dependencies, so two versions of a package can coexist. If a bundle loads two copies of a
peer dependency such as `react`, the build fails and names both.

### A store of packages

`rolldown-npm` keeps packages as build targets, with no `package.json` and no JavaScript checked in.

```sh
buck2 run rules_rolldown//:npm -- add react react-dom @scope/name@^1.2 --dir npm
```

```text
npm/tarballs.json                 versions, URLs, and hashes
npm/react/19.1.0/BUCK             //npm/react/19.1.0:react
npm/scopes/scope/name/1.2.0/BUCK  //npm/scopes/scope/name/1.2.0:name, for @scope/name
```

Dependencies are added too, reusing versions that are already present, but only packages you name are
visible outside the store. The tool checks each tarball against the hash that npm publishes and
records its SHA-256, which Buck2 verifies. A build downloads only the packages it uses. The store
can live in a cell of its own and be used as `my_packages//npm/react/19.1.0:react`.

### Existing npm repositories

If you already have a `pnpm-lock.yaml` (version 9) or `package-lock.json` (version 2 or 3), either
copy its packages into a store:

```sh
buck2 run rules_rolldown//:npm -- sync --lockfile pnpm-lock.yaml --dir npm
```

or keep the lockfile as the source of truth and skip the store:

```sh
buck2 run rules_rolldown//:npm -- lock pnpm-lock.yaml --out npm_lock.json
```

```starlark
load("@rules_rolldown//:defs.bzl", "npm_packages")
load(":npm_lock.json", lock = "value")

npm_packages(lock)  # :react, :@scope/name
```

`npm_lock_test(name = ..., lockfile = "pnpm-lock.yaml", generated = "npm_lock.json")` fails when the
generated file is out of date.

To use a checked-out repository directly, point at its `package.json`:

```starlark
rolldown_npm_lib(
    name = "greeting",
    package_json = "third_party/greeting/package.json",
    srcs = glob(["third_party/greeting/**"]),
    deps = ["//npm/react/19.1.0:react"],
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

- With several entries or dynamic imports, shared chunks can run earlier than in the source order. Set
  `strict_execution_order = True` on the bundle to prevent that, at the cost of larger output.
- A dynamic import first loads its stylesheets and then its code, not both at once.
- Stylesheets have no source maps.
- React components do not accept edits by themselves, so editing one reloads the page unless code around
  it accepts the edit.
- Web workers need a bundle of their own.
- Packages with native binaries are skipped when optional. Install scripts never run.

## Setup

Add this repository as a cell named `rules_rolldown`, next to a cell named `third_party` for Rust
dependencies and shared toolchains, then load `@rules_rolldown//:defs.bzl`. `third_party` builds its
Rust toolchain with a `rules_blood` cell, which needs a `target_platform_detector_spec` entry and
Clang 16+ on `PATH` (or `[blood] cc = /path/to/clang`); this repository's `.buckconfig` shows all
three. `[rolldown] toolchain` and target-based `[rolldown] node` values (such as `my_app//...` or
`third_party//node:node`) must be cell-qualified.

## Development

| Directory | Contents |
|---|---|
| `starlark/` | Logic behind the rules, using no build-system functions |
| `buck2/` | The rules |
| `cli/` | The stock runner binary |
| `runner/` | Compiling, checking, linking, serving, and testing |
| `plugin_api/` | What plugins are written against |
| `plugins/` | Built-in plugins |
| `graph/` | Libraries, packages, and import resolution, shared by the runner and the type checker |
| `typecheck/` | The type checker |
| `npm/` | The `rolldown-npm` tool |

```sh
buck2 build //...
buck2 test //...
```
