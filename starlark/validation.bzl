# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Pure-Starlark load-time and analysis-time validation shared by Bazel and Buck2."""

load(
    ":exports.bzl",
    "has_forbidden_asset_code_ext",
    "has_forbidden_cts_ext",
)

VALID_SCOPES = ("lib", "bundle", "both")
VALID_MODES = ("prod", "dev")
VALID_PLATFORMS = ("browser", "node")
VALID_FORMATS = ("", "esm", "cjs", "iife")
VALID_JSX_VALUES = ("react-jsx", "react-jsxdev", "react", "preserve")
AUTOMATIC_JSX_VALUES = ("react-jsx", "react-jsxdev")
CLASSIC_JSX_VALUES = ("react", "preserve")

TSCONFIG_BOOL_DIAGNOSTIC_KEYS = (
    "noUnusedLocals",
    "noUnusedParameters",
    "noImplicitReturns",
    "noFallthroughCasesInSwitch",
    "noUncheckedIndexedAccess",
    "noPropertyAccessFromIndexSignature",
    "noImplicitOverride",
    "noUncheckedSideEffectImports",
    "allowUnusedLabels",
    "allowUnreachableCode",
    "erasableSyntaxOnly",
)

ALLOWED_TSCONFIG_KEYS = (
    "jsx",
    "jsxImportSource",
    "jsxFactory",
    "jsxFragmentFactory",
    "lib",
) + TSCONFIG_BOOL_DIAGNOSTIC_KEYS

ALLOWED_ASSET_MODULE_TYPES = (
    "text",
    "base64",
    "dataurl",
    "asset",
    "copy",
    "binary",
    "json",
    "css",
    "empty",
)

_FORBIDDEN_CODE_MODULE_TYPES = ("js", "jsx", "ts", "tsx")
_FORBIDDEN_CODE_MODULE_EXTS = ("js", "jsx", "ts", "tsx", "mts", "mjs", "cjs", "cts")

def resolve_module_name(owner, module_name = "", package_name = None):
    """Normalizes `module_name` and optional `package_name` alias."""
    mod = (module_name or "").strip()
    pkg = (package_name or "").strip()
    if mod and pkg and mod != pkg:
        fail("%s: conflicting `module_name` (%r) and `package_name` (%r)" % (owner, mod, pkg))
    return mod or pkg

def validate_tsconfig(owner, tsconfig):
    """Validates a `tsconfig` override dict against the allowed keys."""
    if type(tsconfig) != "dict":
        fail("%s: `tsconfig` must be a dict, got %r" % (owner, tsconfig))
    out = {}
    for key, val in tsconfig.items():
        if key not in ALLOWED_TSCONFIG_KEYS:
            fail(
                "%s: disallowed `tsconfig` key %r (allowed keys: %s)" %
                (owner, key, ", ".join(sorted(ALLOWED_TSCONFIG_KEYS))),
            )
        if key == "jsx":
            if type(val) != "string" or val not in VALID_JSX_VALUES:
                fail("%s: invalid `tsconfig.jsx` %r (expected one of %r)" % (owner, val, list(VALID_JSX_VALUES)))
            out[key] = val
        elif key in ("jsxImportSource", "jsxFactory", "jsxFragmentFactory"):
            if type(val) != "string" or not val.strip() or val != val.strip():
                fail("%s: `tsconfig.%s` must be a non-empty trimmed string, got %r" % (owner, key, val))
            out[key] = val
        elif key == "lib":
            if type(val) != "list":
                fail("%s: `tsconfig.lib` must be a list of strings, got %r" % (owner, val))
            seen_lib = {}
            libs = []
            for entry in val:
                if type(entry) != "string" or not entry.strip() or entry != entry.strip():
                    fail("%s: invalid `tsconfig.lib` entry %r (expected non-empty trimmed string)" % (owner, entry))
                lower = entry.lower()
                if lower in seen_lib:
                    fail("%s: duplicate `tsconfig.lib` entry %r" % (owner, entry))
                seen_lib[lower] = True
                libs.append(entry)
            out[key] = libs
        elif key in TSCONFIG_BOOL_DIAGNOSTIC_KEYS:
            if type(val) != "bool":
                fail("%s: `tsconfig.%s` must be a bool, got %r" % (owner, key, val))
            out[key] = val

    jsx_mode = out.get("jsx")
    if "jsxImportSource" in out and jsx_mode != None and jsx_mode not in AUTOMATIC_JSX_VALUES:
        fail(
            "%s: `tsconfig.jsxImportSource` requires `jsx` to be one of %r, got %r" %
            (owner, list(AUTOMATIC_JSX_VALUES), jsx_mode),
        )
    for classic_key in ("jsxFactory", "jsxFragmentFactory"):
        if classic_key in out and jsx_mode != None and jsx_mode not in CLASSIC_JSX_VALUES:
            fail(
                "%s: `tsconfig.%s` is not allowed with `jsx = %r` (expected one of %r)" %
                (owner, classic_key, jsx_mode, list(CLASSIC_JSX_VALUES)),
            )
    return out

def merge_tsconfigs(owner, plugin_entries, target_tsconfig):
    """Merges plugin `tsconfig` overrides with target `tsconfig` overrides."""
    merged = {}
    plugin_key_owner = {}
    plugin_libs = []
    seen_libs = {}
    for entry in plugin_entries:
        for k, v in entry["tsconfig"].items():
            if k == "lib":
                for lib in v:
                    lower = lib.lower()
                    if lower not in seen_libs:
                        seen_libs[lower] = True
                        plugin_libs.append(lib)
                continue
            prev = merged.get(k)
            if prev != None and prev != v:
                fail(
                    "%s: conflicting plugin `tsconfig.%s`: %r (from %s) vs %r (from %s)" %
                    (owner, k, prev, plugin_key_owner[k], v, entry["label"]),
                )
            merged[k] = v
            plugin_key_owner[k] = entry["label"]
    if plugin_libs:
        merged["lib"] = plugin_libs
    if target_tsconfig:
        for k, v in target_tsconfig.items():
            merged[k] = v
    return validate_tsconfig(owner, merged) if merged else {}

def validate_module_types(owner, module_types):
    """Validates `module_types` dict — asset loaders only."""
    if type(module_types) != "dict":
        fail("%s: `module_types` must be a dict, got %r" % (owner, module_types))
    out = {}
    for ext, loader in module_types.items():
        if type(ext) != "string" or not ext.strip() or ext != ext.strip():
            fail("%s: invalid `module_types` extension key %r (expected non-empty trimmed string)" % (owner, ext))
        norm_ext = ext.lstrip(".").lower()
        if norm_ext in _FORBIDDEN_CODE_MODULE_EXTS:
            fail(
                "%s: `module_types[%r]` is not allowed — %r is a code extension; `module_types` supports asset loaders only" %
                (owner, ext, ext),
            )
        if type(loader) != "string" or not loader.strip():
            fail("%s: invalid `module_types[%r]` loader %r (expected non-empty string)" % (owner, ext, loader))
        norm = loader.strip().lower()
        if norm in _FORBIDDEN_CODE_MODULE_TYPES:
            fail(
                "%s: `module_types[%r] = %r` is not allowed — `module_types` supports asset loaders only" %
                (owner, ext, loader),
            )
        if norm not in ALLOWED_ASSET_MODULE_TYPES:
            fail(
                "%s: unsupported `module_types[%r]` loader %r (allowed asset loaders: %s)" %
                (owner, ext, loader, ", ".join(ALLOWED_ASSET_MODULE_TYPES)),
            )
        out[ext] = norm
    return out

def validate_virtual_specifiers(owner, attr_name, values):
    """Validates bare/scheme virtual module specifiers declared on a plugin."""
    seen = {}
    out = []
    for raw in values:
        if not raw or not raw.strip() or raw != raw.strip():
            fail("%s: `%s` entry must be a non-empty trimmed string, got %r" % (owner, attr_name, raw))
        if raw.startswith("\0") or raw.startswith("./") or raw.startswith("../"):
            fail(
                "%s: invalid `%s` entry %r (must be a bare/scheme virtual specifier, not relative or NUL-prefixed)" %
                (owner, attr_name, raw),
            )
        if raw in seen:
            fail("%s: duplicate `%s` entry %r" % (owner, attr_name, raw))
        seen[raw] = True
        out.append(raw)
    return tuple(out)

def validate_plugin_definition(owner, scope, modes, emits_entry = False):
    """Validates `rolldown_plugin` scope, modes, and entry-emission invariants."""
    if scope not in VALID_SCOPES:
        fail("%s: invalid `scope` %r (expected one of %r)" % (owner, scope, list(VALID_SCOPES)))
    if not modes:
        fail("%s: `modes` must not be empty" % owner)
    seen = {}
    for m in modes:
        if m not in VALID_MODES:
            fail("%s: invalid mode %r (expected subset of %r)" % (owner, m, list(VALID_MODES)))
        if m in seen:
            fail("%s: duplicate mode %r" % (owner, m))
        seen[m] = True
    if emits_entry and scope == "lib":
        fail("%s: `emits_entry = True` requires `scope` to be \"bundle\" or \"both\", got \"lib\"" % owner)

def validate_rolldown_lib_args(
        name,
        srcs = None,
        assets = None,
        exports = None,
        module_name = "",
        package_name = None,
        prebundle = False,
        cli = None,
        sourcemap = False,
        tsconfig = None,
        module_types = None,
        platform = "browser"):
    """Validates `rolldown_lib` load-time invariants shared across Bazel and Buck2."""
    owner = "rolldown_lib(%s)" % name
    if platform not in VALID_PLATFORMS:
        fail("%s: `platform` must be one of %r (got %r)" % (owner, list(VALID_PLATFORMS), platform))
    resolve_module_name(owner, module_name = module_name, package_name = package_name)
    if not srcs and not assets:
        fail("%s: specify at least one file in `srcs` or `assets`" % owner)
    for src in (srcs or []):
        if type(src) == "string" and has_forbidden_cts_ext(src):
            fail("%s: CommonJS TypeScript file %r (`.cts`/`.d.cts`) is unsupported" % (owner, src))
    for asset in (assets or []):
        if type(asset) == "string" and has_forbidden_asset_code_ext(asset):
            fail("%s: code/typing file %r is not allowed in `assets`; move code files to `srcs`" % (owner, asset))
    if tsconfig != None and type(tsconfig) != "dict":
        fail("%s: `tsconfig` must be a dict, got %s" % (owner, type(tsconfig)))
    if module_types != None and type(module_types) != "dict":
        fail("%s: `module_types` must be a dict, got %s" % (owner, type(module_types)))
    if prebundle:
        if not srcs:
            fail("%s: `srcs` must not be empty when `prebundle = True`" % owner)
        if exports == None and len(srcs) != 1:
            fail(
                "%s: `exports` (e.g. `exports = {\".\": \"index.ts\"}`) is required when `prebundle = True` with multiple `srcs`" % owner,
            )
        return
    prebundle_only = []
    if cli:
        prebundle_only.append("cli")
    if sourcemap:
        prebundle_only.append("sourcemap")
    if prebundle_only:
        fail(
            "%s: %s only apply when `prebundle = True`" %
            (owner, ", ".join(["`%s`" % opt for opt in prebundle_only])),
        )

def lower_bundle_entries(name, entries):
    """Validates and lowers `rolldown_bundle(entries = {...})` into parallel lists."""
    if type(entries) != "dict" or not entries:
        fail("rolldown_bundle(%s): `entries` must be a non-empty dict mapping entry name to `rolldown_lib` or file label, got %r" % (name, entries))
    entry_names = []
    entry_targets = []
    entry_target_indices = []
    target_to_idx = {}
    for ename in sorted(entries.keys()):
        if type(ename) != "string" or not ename.strip() or ename.startswith("/") or ename.endswith("/") or ".." in ename.split("/"):
            fail("rolldown_bundle(%s): invalid `entries` key %r (must be a non-empty relative entry name without `..`)" % (name, ename))
        target = entries[ename]
        if type(target) != "string" or not target.strip():
            fail("rolldown_bundle(%s): `entries[%r]` must be a non-empty label string, got %r" % (name, ename, target))
        idx = target_to_idx.get(target)
        if idx == None:
            idx = len(entry_targets)
            target_to_idx[target] = idx
            entry_targets.append(target)
        entry_names.append(ename)
        entry_target_indices.append(idx)
    return {
        "entry_names": entry_names,
        "entry_targets": entry_targets,
        "entry_target_indices": entry_target_indices,
    }

def resolve_bundle_format(format = "", is_dir = False, platform = "browser"):
    """Resolves effective output format (`esm`, `cjs`, or `iife`) and validates platform compatibility."""
    if format not in VALID_FORMATS:
        fail("unsupported bundle `format` %r (expected one of %r)" % (format, list(VALID_FORMATS)))
    resolved = format if format else ("esm" if (is_dir or platform == "node") else "esm")
    if platform == "node" and resolved == "iife":
        fail("`format = \"iife\"` is not supported when `platform = \"node\"` (use \"esm\" or \"cjs\")")
    return resolved

def validate_rolldown_bundle_args(
        name,
        dep = None,
        deps = None,
        entry = "",
        entries = None,
        assets = None,
        plugins = None,
        format = "",
        platform = "browser",
        port = 0,
        extra_kwargs = None):
    """Validates `rolldown_bundle` load-time invariants — strictly rejects `srcs`."""
    owner = "rolldown_bundle(%s)" % name
    if platform not in VALID_PLATFORMS:
        fail("%s: `platform` must be one of %r (got %r)" % (owner, list(VALID_PLATFORMS), platform))
    if format not in VALID_FORMATS:
        fail("%s: `format` must be one of %r (got %r)" % (owner, list(VALID_FORMATS), format))
    if platform == "node":
        if format == "iife":
            fail("%s: `format = \"iife\"` is not supported when `platform = \"node\"` (use \"esm\" or \"cjs\")" % owner)
        if port != 0 and port != 4173:
            fail("%s: `port` is not supported when `platform = \"node\"`" % owner)
    kwargs_dict = extra_kwargs or {}
    for forbidden_attr, hint in (
        ("srcs", "move code files to a `rolldown_lib` in `dep`/`deps`/`entries` and static assets to `assets` or `data`"),
        ("tsconfig", "configure `tsconfig` on individual `rolldown_lib` targets instead"),
        ("module_types", "configure asset `module_types` on individual `rolldown_lib` targets instead"),
        ("alias", "use `exports` + `module_name` or plugin options instead"),
    ):
        if forbidden_attr in kwargs_dict:
            fail("%s: `%s` is not supported on `rolldown_bundle` — %s" % (owner, forbidden_attr, hint))
    if dep and deps:
        fail("%s: specify either `dep` or `deps`, not both" % owner)
    clean_entry = entry.strip() if entry else ""
    if clean_entry and entries != None:
        fail("%s: specify either `entry` or `entries`, not both" % owner)
    for asset in (assets or []):
        if type(asset) == "string" and has_forbidden_asset_code_ext(asset):
            fail(
                "%s: code file %r is not allowed in `assets`; move code files to a `rolldown_lib` in `dep`/`deps` (or `data` for opaque static passthrough)" %
                (owner, asset),
            )
    if not clean_entry and entries == None and not plugins:
        fail("%s: specify `entry`, `entries`, or an entry-emitting plugin in `plugins`" % owner)

def validate_attached_plugins(owner_label, plugin_records, allowed_scopes):
    """Validates plugin uniqueness and scope compatibility.

    Each record is a dict with `plugin`, `label`, `scope`.
    """
    seen = {}
    for rec in plugin_records:
        pid = rec["plugin"]
        if pid in seen:
            fail("%s: duplicate plugin %r (%s) in `plugins`" % (owner_label, pid, rec["label"]))
        if rec["scope"] not in allowed_scopes:
            fail(
                "%s: plugin %r (%s) has scope %r, which is not allowed here (expected one of %r)" %
                (owner_label, pid, rec["label"], rec["scope"], list(allowed_scopes)),
            )
        seen[pid] = rec["label"]

def validate_cli_plugins(owner_label, cli_label, registered_plugin_ids, required_pairs):
    """Fails fast if any `(plugin_id, scope_label)` is missing from `cli`."""
    registered = {pid: True for pid in registered_plugin_ids}
    missing = []
    for req_plugin, req_owner in required_pairs:
        if req_plugin not in registered:
            missing.append("%r (required by %s)" % (req_plugin, req_owner))
    if missing:
        fail(
            "%s: cli %s is missing required plugin(s): %s — declare a `rolldown_cli(plugins = [...])` that includes them" %
            (owner_label, cli_label, ", ".join(missing)),
        )

def check_virtual_module_contracts(owner_label, required_contracts, attached_plugin_ids):
    """Fails fast if any transitive virtual-module contract plugin is not attached to the bundle."""
    attached = {pid: True for pid in attached_plugin_ids}
    missing = []
    seen = {}
    for req in required_contracts:
        pid = req["plugin"]
        if pid not in attached and pid not in seen:
            seen[pid] = True
            missing.append("%s (%r, required by %s)" % (req["label"], pid, req["owner"]))
    if missing:
        fail(
            "%s: missing virtual-module contract plugin(s) in `plugins`: %s" %
            (owner_label, ", ".join(missing)),
        )
