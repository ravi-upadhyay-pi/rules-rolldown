# rules-rolldown

Dual **Bazel (Bzlmod)** and **Buck2** build rules for modern TypeScript and JavaScript web applications powered directly by real **Rolldown** and **Oxc** — with zero `package.json` or `node_modules` sprawl.

## Architecture

| Directory | Role |
|---|---|
| `starlark/` | Pure-Starlark core shared by Bazel and Buck2 (zero build-system globals): load-time validation, `exports` lowering & stem calculation, graph ownership & scope serialization, manifest/CLI builders, and browser-only-for-screenshots test policy. |
| `bazel/` | Thin Bazel 9 (Bzlmod) adapter with O(1) `depset` propagation, `OutputGroupInfo(_validation = ...)` for `OxcDepCheck`, composable `rolldown_cli`, `rolldown_plugin`/`oxc_plugin`, `rolldown_lib`, `rolldown_npm_lib`, `rolldown_bundle`, `rolldown_dev`, and `rolldown_test`. |
| `buck2/` | Thin Buck2 adapter wrapping the exact same `starlark/` core with `transitive_set()` merges, `DefaultInfo`, `RunInfo`, and `ExternalRunnerTestInfo` (re-exported at root `//:defs.bzl`). |
| `crates/` | Real Rust workspace backed by `rolldown` and `oxc_parser`: `oxc_resolve`, `oxc_depcheck`, `rolldown_plugin` SDK (`rules_rolldown_plugin`), `rolldown_runner` CLI, and first-party plugins (`oxc_banner_plugin`, `oxc_define_plugin`, `rolldown_plugin_html`). |
| `examples/basic_app/` | Complete TypeScript + JS example demonstrating `rolldown_npm_lib`, `prebundle = False`, multi-export `prebundle = True`, scoped plugins, HTML emission, dev serving, and white-box tests under both `BUILD.bazel` and `BUCK`. |

### Core Design Principles

- **Transparent vs. Prebundled Libraries**:
  - `rolldown_lib(prebundle = False)` runs **zero** bundle actions — it validates imports with metadata-only `OxcDepCheck` and forwards raw TypeScript/JavaScript sources transparently in O(1).
  - `rolldown_lib(prebundle = True)` compiles a cached multi-entry/multi-chunk `<name>_prebundle/` ESM directory (`<stem>.mjs` + shared `chunk-*.mjs`) with declared dependencies externalized and **excluded from action inputs**, so upstream edits never invalidate its cache.
- **Explicit `exports` + `module_name` Boundaries**:
  - Declare package-style exports (`module_name = "@app/ui"`, `exports = {".": "ui/button.ts", "./badge": "ui/badge.ts"}`) enforced statically by `oxc-depcheck` and at bundle time by `WorkspacePlugin`. Wildcard `*` exports are disallowed.
- **Metadata-Only `OxcDepCheck`**:
  - Powered by `oxc_parser`, checking strict direct deps, unused deps, `keep_deps`, `exports` boundaries, JSX runtimes, CSS `@import`/`url(...)`, and `browser` vs. `node` platform built-ins without reading upstream file contents.
- **Single-Binary Composable Plugins (`rolldown_cli` & `ScopedPlugin`)**:
  - `rolldown_cli(name, plugins = [...])` links all Rust `rolldown_plugin::Plugin` crates once into a single binary with zero per-plugin IPC overhead. Targets without custom plugins automatically reuse the prebuilt default CLI.
  - Per-library plugins are allowlist-scoped via `ScopedPlugin` to only that library's own `srcs`/`assets`, with fail-fast usage tracking when an attached plugin matches zero files.
- **Clean Bundles & Raw-Source Dev Mode**:
  - `rolldown_bundle` intentionally rejects `srcs` — accepting only `rolldown_lib` targets in `dep`/`deps`/`entries` plus static `assets`/`data`.
  - `rolldown_dev` consumes raw sources for **both** `prebundle = True` and `prebundle = False` libraries so live development stays fast with full prod/dev parity.
- **Strict Test Policy**:
  - `rolldown_test` defaults to `happy-dom`; `env = "browser"` is strictly gated on `screenshot = True`. White-box unit tests use `associates = [...]` to access raw sources with relaxed `exports`.

## Quick Start

### Cargo (Rust workspace & real Rolldown integration tests)

```sh
cargo test --manifest-path crates/Cargo.toml
cargo clippy --manifest-path crates/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path crates/Cargo.toml --all --check
```

### Bazel (Bzlmod, Bazel 9.4.0)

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
