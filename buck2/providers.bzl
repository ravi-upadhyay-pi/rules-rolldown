# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Buck2 providers and transitive sets for rules-rolldown."""

RolldownFileSet = transitive_set()
RolldownScopeSet = transitive_set()
RolldownPrebundledSet = transitive_set()
RolldownStringSet = transitive_set()
RolldownContractSet = transitive_set()

RolldownPluginInfo = provider(
    doc = "Metadata for a Rust crate implementing `rolldown_plugin::Plugin`.",
    fields = {
        "label": provider_field(str),
        "plugin": provider_field(str),
        "crate_name": provider_field(str),
        "scope": provider_field(str),
        "modes": provider_field(list[str], default = ["prod", "dev"]),
        "dir_output": provider_field(bool, default = False),
        "emits_entry": provider_field(bool, default = False),
        "track_usage": provider_field(bool, default = True),
        "tsconfig": provider_field(dict[str, typing.Any], default = {}),
        "virtual_modules": provider_field(list[str], default = []),
        "virtual_module_prefixes": provider_field(list[str], default = []),
        "runtime_deps": provider_field(list[typing.Any], default = []),
    },
)

OxcPluginInfo = RolldownPluginInfo

RolldownCliInfo = provider(
    doc = "Composable `rolldown_cli` plugin registry and executable.",
    fields = {
        "plugin_specs": provider_field(list[typing.Any], default = []),
        "crate_name": provider_field(str, default = ""),
        "exe": provider_field(Artifact),
    },
)

RolldownGroupInfo = provider(
    doc = "Metadata for a transparent `rolldown_lib(prebundle = False)` target.",
    fields = {
        "srcs": provider_field(list[Artifact], default = []),
        "assets": provider_field(list[Artifact], default = []),
        "module_name": provider_field(str, default = ""),
        "exports": provider_field(dict[str, str], default = {}),
        "scope_spec": provider_field(dict[str, typing.Any]),
    },
)

RolldownLibraryInfo = provider(
    doc = "Pre-bundled multi-entry/multi-chunk `<name>_prebundle/` directory output.",
    fields = {
        "prebundle_dir": provider_field(Artifact),
        "export_entry_map": provider_field(dict[str, str], default = {}),
        "exports": provider_field(dict[str, str], default = {}),
        "module_name": provider_field(str, default = ""),
        "raw_srcs": provider_field(list[Artifact], default = []),
        "assets": provider_field(list[Artifact], default = []),
        "scope_spec": provider_field(dict[str, typing.Any]),
    },
)

RolldownSourceInfo = provider(
    doc = "Sealed transitive runtime and dependency-metadata provider for Rolldown libraries.",
    fields = {
        "label": provider_field(str),
        "direct_sources": provider_field(list[Artifact], default = []),
        "direct_owned_files": provider_field(list[Artifact], default = []),
        "direct_owned_dirs": provider_field(list[Artifact], default = []),
        "direct_module_mappings": provider_field(dict[str, str], default = {}),
        "direct_bare_modules": provider_field(list[str], default = []),
        "module_name": provider_field(str, default = ""),
        "exports": provider_field(dict[str, str], default = {}),
        "is_ambient_dts": provider_field(bool, default = False),
        "platform": provider_field(str, default = "browser"),
        "transitive_sources": provider_field(RolldownFileSet),
        "transitive_assets": provider_field(RolldownFileSet),
        "tree_dirs": provider_field(RolldownFileSet),
        "lib_scopes": provider_field(RolldownScopeSet),
        "prebundled_libs": provider_field(RolldownPrebundledSet),
        "module_mappings": provider_field(RolldownStringSet),
        "dts_modules": provider_field(RolldownStringSet),
        "required_contract_plugins": provider_field(RolldownContractSet),
    },
)

RolldownManifestInfo = provider(
    doc = "Shared source-graph manifests (`manifest_file`, `dev_manifest_file`) and inputs.",
    fields = {
        "bundle_inputs": provider_field(list[Artifact], default = []),
        "dev_inputs": provider_field(list[Artifact], default = []),
        "has_entry": provider_field(bool, default = False),
        "has_multiple_entries": provider_field(bool, default = False),
        "has_dir_output_plugin": provider_field(bool, default = False),
        "manifest_file": provider_field(Artifact),
        "dev_manifest_file": provider_field(Artifact),
        "static_files": provider_field(list[Artifact], default = []),
        "prod_required_plugins": provider_field(list[typing.Any], default = []),
        "dev_required_plugins": provider_field(list[typing.Any], default = []),
        "platform": provider_field(str, default = "browser"),
    },
)

RolldownBundleInfo = provider(
    doc = "Single-file module bundle output.",
    fields = {
        "js": provider_field(Artifact),
        "sourcemap": provider_field(Artifact | None, default = None),
    },
)

RolldownPageInfo = provider(
    doc = "Directory bundle output (`index.html`, chunks, and static assets).",
    fields = {
        "entry": provider_field(str, default = "index.html"),
        "site_dir": provider_field(Artifact),
        "static_files": provider_field(list[Artifact], default = []),
    },
)

NpmSourceInfo = provider(
    doc = "Materialized source artifact for a public npm package.",
    fields = {
        "package": provider_field(str),
        "version": provider_field(str),
        "source": provider_field(Artifact),
        "manifest": provider_field(Artifact),
    },
)
