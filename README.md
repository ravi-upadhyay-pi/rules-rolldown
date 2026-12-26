# rules-rolldown

Dual **Bazel (Bzlmod)** and **Buck2** build rules for TypeScript and JavaScript applications, powered directly by **Rolldown** and **Oxc** — with zero `package.json` or `node_modules` sprawl.

## Internal Rules & Guarantees

### Library vs. Bundle Isolation

- **Library plugins stay inside their library.** Plugins on `rolldown_lib(plugins = [...])` are allowlist-scoped to only that library's own `srcs` and `assets`. They never leak to dependents or dependencies, and they always run before bundle plugins.
- **Bundle plugins never touch library code.** Plugins on `rolldown_bundle(plugins = [...])` operate on bundle-level outputs (`render_chunk`, `generate_bundle`, banners/footers), virtual modules, and bundle-owned `assets`. They never run `load`, `transform`, or `transform_ast` on files owned by any `rolldown_lib` (neither `prebundle = False` raw sources nor `prebundle = True` `.mjs` chunks).
- **Per-library `tsconfig` and `define` never get overridden.** Per-library `tsconfig` (JSX) and `define` apply strictly to that library's own `srcs`. Bundle `define` applies only to keys not already defined by a library, and never rewrites `prebundle = True` libraries — in both prod and dev builds.
- **Fail-fast unused plugins.** Any user-declared plugin that matches zero files or outputs fails the build instead of silently doing nothing.

### `prebundle = False` vs. `prebundle = True`

- **`prebundle = False` (default):** Emits zero `.mjs` files and runs zero bundle actions — only metadata-only `OxcDepCheck`. Raw TypeScript/JavaScript sources forward directly to the final bundle.
- **`prebundle = True`:** Compiles a cached `<name>_prebundle/` directory (`<stem>.mjs` entries plus shared `chunk-*.mjs` splits) with all `deps` externalized and excluded from action inputs, so upstream edits never invalidate its cache. Its prod plugins run once during prebundling and never re-run at bundle time.

### Boundaries & Dependency Checking

- **Explicit `exports` + `module_name`:** Libraries declare explicit public entrypoints (`module_name = "@app/ui"`, `exports = {".": "ui/button.ts", "./badge": "ui/badge.ts"}`) with no `*` wildcards. Unexported files remain private and cannot be imported by other targets.
- **Metadata-only `OxcDepCheck`:** Parses each library's own sources with Oxc (without reading upstream file contents) to enforce strict direct dependencies, catch unused dependencies (with `keep_deps` as an explicit escape hatch), validate `exports`, check JSX/CSS imports, and block `node:*` built-ins on `platform = "browser"` targets.

### Bundles, CLI Synthesis, Dev Mode & Tests

- **No `srcs` on bundles:** `rolldown_bundle` rejects `srcs`; it only accepts `rolldown_lib` targets in `dep`/`deps`/`entries` plus static `assets`/`data`.
- **Single-binary plugin CLI:** `rolldown_cli(name, plugins = [...])` links all Rust plugins once into one native binary with zero IPC overhead. Targets without custom plugins automatically reuse the default prebuilt CLI.
- **Raw-source dev mode:** `rolldown_dev` reads raw sources for **all** libraries — including `prebundle = True` — for fast live rebuilds with full prod/dev parity.
- **Strict test environments:** `rolldown_test` defaults to `happy-dom`; `env = "browser"` is strictly gated on `screenshot = True`. White-box unit tests declare `associates = [...]` to access raw sources with relaxed `exports`.

## Repository Layout

| Directory | Purpose |
|---|---|
| `starlark/` | Pure-Starlark core shared by Bazel and Buck2 (zero build-system globals): validation, `exports` lowering, graph ownership, manifest/CLI builders, and test policy. |
| `bazel/` | Thin Bazel (Bzlmod) adapter exposing `rolldown_cli`, `rolldown_plugin`, `rolldown_lib`, `rolldown_npm_lib`, `rolldown_bundle`, `rolldown_dev`, and `rolldown_test`. |
| `buck2/` | Thin Buck2 adapter wrapping the same `starlark/` core (re-exported at root `//:defs.bzl`). |
| `crates/` | Rust workspace built on `rolldown` and `oxc`: `oxc_resolve`, `oxc_depcheck`, `rolldown_plugin` SDK, `rolldown_runner` CLI, and built-in plugins (`oxc_banner_plugin`, `oxc_define_plugin`, `rolldown_plugin_html`). |
| `examples/basic_app/` | End-to-end TypeScript example with both `BUILD.bazel` and `BUCK`. |
| `tests/` | Starlark unit/purity tests, Buck2 parity tests, `oxc-depcheck` tests, and Bazel bundle E2E tests. |

## Quick Start

### Rust Workspace (Cargo)

```sh
cargo test --manifest-path crates/Cargo.toml
cargo clippy --manifest-path crates/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path crates/Cargo.toml --all --check
```

### Bazel (Bzlmod)

```sh
bazel test //...
bazel build //examples/basic_app:app
bazel run //examples/basic_app:app_dev -- --once
```

### Buck2

```sh
buck2 build //examples/basic_app:app
buck2 test //examples/basic_app/...
buck2 run //examples/basic_app:app_dev
```
