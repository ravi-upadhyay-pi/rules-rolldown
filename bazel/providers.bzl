# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Core Bazel providers and label helpers for rules-rolldown."""

def format_label(label):
    """Formats a Bazel `Label` consistently as `//pkg:name` (or `@repo//pkg:name`)."""
    prefix = ("@" + label.repo_name) if label.repo_name else ""
    return "%s//%s:%s" % (prefix, label.package, label.name)

RolldownPluginInfo = provider(
    doc = "Metadata and Rust crate forwarding for a `rolldown_plugin` / `oxc_plugin` target.",
    fields = {
        "label": "Canonical label string of the plugin target.",
        "plugin": "Canonical Rust type path implementing `rolldown_plugin::Plugin + serde::Deserialize`.",
        "crate_name": "Rust crate identifier of the plugin's `rust_library`.",
        "scope": "Attachment scope: `\"lib\"`, `\"bundle\"`, or `\"both\"`.",
        "modes": "Tuple subset of `(\"prod\", \"dev\")` specifying active build modes.",
        "tools": "Dict `{tool_name: Target}` of exec-configured external tool targets.",
        "dir_output": "Bool: whether this plugin emits multiple/named files requiring directory output.",
        "emits_entry": "Bool: whether this plugin supplies bundle entry points.",
        "track_usage": "Bool: fail fast if plugin matches 0 files/assets.",
        "tsconfig": "Dict of validated TypeScript compiler option overrides contributed by this plugin.",
        "virtual_modules": "Tuple of exact virtual module specifiers resolved by this plugin.",
        "virtual_module_prefixes": "Tuple of virtual module specifier prefixes resolved by this plugin.",
        "runtime_deps": "Tuple of runtime dependency `Target`s propagated when this plugin is active.",
    },
)

RolldownCliInfo = provider(
    doc = "Composable `rolldown_cli` plugin factory registry and unified runner executable.",
    fields = {
        "plugin_specs": "`depset` of `struct(plugin = ..., label = ...)` registered in this CLI.",
        "crate_name": "Rust crate identifier of this CLI's composable registry `rust_library` (empty for default_cli).",
        "exe": "`FilesToRunProvider` for the unified `rolldown-runner` CLI binary.",
        "runfiles": "`runfiles` for the CLI binary.",
    },
)

RolldownGroupInfo = provider(
    doc = "Metadata for a transparent non-prebundled `rolldown_lib(prebundle = False)` target.",
    fields = {
        "srcs": "`depset` of direct source `File`s owned by this library.",
        "assets": "`depset` of direct non-code asset `File`s owned by this library.",
        "module_name": "Optional bare package name paired with `exports` (empty string if unset).",
        "exports": "Dict mapping export subpath (`\".\"` / `\"./subpath\"`) to canonical short_path.",
        "scope_spec": "Scoped plugin/define/module_types/jsx/exports config struct owned by this library.",
    },
)

RolldownLibraryInfo = provider(
    doc = "Pre-bundled multi-entry/multi-chunk `esnext` ESM directory (`prebundle_dir`), export mappings, and raw sources.",
    fields = {
        "prebundle_dir": "Declared `<name>_prebundle/` output directory `File`.",
        "export_entry_map": "Dict mapping exported code source `short_path` to relative `<stem>.mjs` path inside `prebundle_dir`.",
        "exports": "Dict mapping export subpath (`\".\"` / `\"./subpath\"`) to canonical source/asset `short_path`.",
        "module_name": "Optional bare package name paired with `exports` (empty string if unset).",
        "raw_srcs": "`depset` of raw source `File`s owned by this library (used by `rolldown_dev` and white-box tests).",
        "assets": "`depset` of non-code asset `File`s owned by this library.",
        "scope_spec": "Scoped plugin/define/module_types/jsx/exports config struct owned by this library.",
    },
)

RolldownSourceInfo = provider(
    doc = "Sealed O(1) transitive runtime and dependency-metadata provider for Rolldown libraries.",
    fields = {
        "label": "Canonical label string of this target.",
        "direct_sources": "List of direct runtime code `File`s on this target.",
        "direct_owned_files": "`depset` of direct owned `File`s (runtime + assets) for `OxcDepCheck`.",
        "direct_owned_dirs": "`depset` of direct owned directory `File`s for `OxcDepCheck`.",
        "direct_module_mappings": "Dict `{mod_key: workspace_root}` directly exposed by this target.",
        "direct_bare_modules": "Tuple of exact bare module specifiers directly exposed by this target.",
        "module_name": "Optional npm-style package name directly declared on this target.",
        "exports": "Optional npm-style `{subpath: canonical_short_path}` dict directly declared on this target.",
        "is_ambient_dts": "Bool: True for ambient `.d.ts` targets.",
        "platform": "Target runtime platform (`\"browser\"` or `\"node\"`).",
        "transitive_sources": "`depset` of transitive non-prebundled code `File`s.",
        "transitive_assets": "`depset` of transitive non-code asset `File`s.",
        "tree_dirs": "`depset` of transitive runtime directory `File`s.",
        "lib_scopes": "`depset` of `scope_spec` structs for transitive non-prebundled libraries.",
        "prebundled_libs": "`depset` of per-library structs for transitive `rolldown_lib(prebundle = True)` deps.",
        "base_inputs": "`depset` of transitive non-prebundled runtime `File`s.",
        "module_mappings": "`depset` of encoded `\"mod_key=workspace_root\"` strings.",
        "dts_modules": "`depset` of ambient `.d.ts`-only module specifiers.",
        "extensions": "Dict mapping plugin extension key to `depset` of encoded JSON strings.",
        "required_contract_plugins": "`depset` of `struct(plugin = ..., label = ..., owner = ...)` for transitive virtual-module contracts.",
    },
)

RolldownManifestInfo = provider(
    doc = "Shared source-graph manifests (`manifest_file`, `dev_manifest_file`), staged inputs, tools, and required plugin IDs.",
    fields = {
        "bundle_inputs": "`depset` of all `File`s needed by production `RolldownBundle` actions.",
        "dev_inputs": "`depset` of all `File`s needed by `rolldown_dev` runfiles.",
        "has_entry": "Bool: whether the manifest specifies at least one direct JS/TS entry.",
        "has_multiple_entries": "Bool: whether the manifest specifies plural `entries`.",
        "has_dir_output_plugin": "Bool: whether any active plugin requires directory output.",
        "manifest_file": "Generated `<name>_manifest.json` `File` (production mode).",
        "dev_manifest_file": "Generated `<name>_dev_manifest.json` `File` (dev raw-source mode).",
        "static_files": "List of static asset/data `File`s staged alongside bundle outputs.",
        "plugin_tools": "List of exec-configured tool `File`/`FilesToRunProvider` objects for production actions.",
        "dev_tool_runfiles": "`runfiles` object carrying all dev plugin tools and their runfiles.",
        "prod_required_plugins": "List of `(plugin_id, owner_label)` required in `cli` for production builds.",
        "dev_required_plugins": "List of `(plugin_id, owner_label)` required in `cli` for dev builds.",
        "platform": "Target runtime platform (`\"browser\"` or `\"node\"`).",
    },
)

RolldownBundleInfo = provider(
    doc = "Single-file module bundle output (`js` and optional `sourcemap`).",
    fields = {
        "js": "Primary compiled `.mjs`/`.cjs`/`.js` `File`.",
        "sourcemap": "Optional external `.map` `File` when `sourcemap = True`, or `None`.",
    },
)

RolldownPageInfo = provider(
    doc = "Directory bundle output (`entry`, `site_dir`, and `static_files`).",
    fields = {
        "entry": "Site-relative entry filename inside `site_dir` (default `\"index.html\"`).",
        "site_dir": "Declared `<name>_rolldown_bundle/` output directory `File`.",
        "static_files": "List of static asset `File`s staged alongside `site_dir`.",
    },
)

NpmSourceInfo = provider(
    doc = "Materialized source artifact for a public npm package.",
    fields = {
        "package": "npm package name (e.g. `\"react\"`).",
        "version": "Pinned package version.",
        "source": "Materialized JS source `File`.",
        "manifest": "Generated npm fetch metadata JSON `File`.",
    },
)
