# rules-rolldown

Buck2 build rules for building web apps directly with Rolldown and OXC tooling without `package.json`.

## Architecture

- **`rolldown_lib(prebundle = False)`**: Transparent dependency boundary that forwards raw source files, transitive dependencies, externals, and plugins directly to downstream targets with zero build action overhead.
- **`rolldown_lib(prebundle = True)`**: Package-like cached boundary that invokes a single synthesized Rolldown runner binary to emit `<name>.mjs`. Declared dependencies stay external so shared libraries like React are never bundled multiple times across layers.
- **`rolldown_npm_lib`**: Helper wrapping `rolldown_lib(prebundle = True)` with an explicit npm package source rule so public npm packages can be consumed as cached `.mjs` dependencies without `package.json` or `node_modules`.
- **`rolldown_bundle`**: Final application bundle rule. Accepts no `srcs`—only `rolldown_lib` targets in `deps` and an entry module—and links prebundled `.mjs` artifacts plus transparent raw sources into the final output.
- **`oxc_plugin`**: Declares a Rust plugin crate implementing the `RolldownPlugin` trait. All plugins used by a target are synthesized into a single CLI binary by the runner so each build executes once with zero per-plugin API overhead.
- **Generated targets**:
  - `rolldown_lib` and `rolldown_bundle` generate `<name>_test` and `<name>_test_watch`. Non-browser tests default to `happy-dom`; browser mode is strictly gated on screenshot-based tests.
  - `rolldown_bundle` also generates `<name>_dev` and `<name>_dev_watch`.

## North Star

`rules-rolldown` eliminates `package.json`, `node_modules` sprawl, and ad-hoc JavaScript bundler scripts by making Buck2 the single source of truth for modern web builds. Every stage is modeled as explicit, hermetic, cacheable build actions backed by OXC and Rolldown.

## Quick Start

```bash
cargo test --manifest-path crates/Cargo.toml
buck2 build //examples/basic_app:app
buck2 test //examples/basic_app/...
buck2 run //examples/basic_app:app_dev
```
