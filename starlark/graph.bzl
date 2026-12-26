# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Pure-Starlark transitive graph merging, scope serialization, and ownership validation."""

def dedupe_preserve_order(items):
    """Deduplicates hashable items while preserving first-seen order."""
    seen = {}
    out = []
    for item in items:
        if item not in seen:
            seen[item] = True
            out.append(item)
    return out

def encode_kv_entries(mapping):
    """Encodes a `{key: value}` dict into sorted `\"key=value\"` strings."""
    if not mapping:
        return []
    return [k + "=" + mapping[k] for k in sorted(mapping.keys())]

def decode_kv_entries(entries):
    """Decodes an iterable of `\"key=value\"` strings into a `{key: value}` dict."""
    out = {}
    for entry in entries:
        key, sep, val = entry.partition("=")
        if sep:
            out[key] = val
    return out

def check_scope_ownership(owner_label, scope_records):
    """Fails fast when two distinct `rolldown_lib` scopes claim ownership of the same source file."""
    seen_srcs = {}
    for s in scope_records:
        owner_key = s.get("owner_key") or s["label"]
        for sp in s.get("srcs", []):
            prev = seen_srcs.get(sp)
            if prev != None and prev["owner_key"] != owner_key:
                fail(
                    "%s: source file %r is owned by multiple `rolldown_lib` scopes: %s and %s" %
                    (owner_label, sp, prev["label"], s["label"]),
                )
            seen_srcs[sp] = {"owner_key": owner_key, "label": s["label"]}

def serialize_scope(scope, mode, is_prod_prebundled = False, relax_exports = False):
    """Serializes a library scope dict into the manifest `ScopeSpec` format."""
    active_plugins = []
    if not is_prod_prebundled:
        active_plugins = [
            {
                "plugin": p["plugin"],
                "options": p["options"],
                "track_usage": p["track_usage"],
            }
            for p in scope.get("plugins", [])
            if mode in p["modes"]
        ]
    exports_map = {} if relax_exports else dict(scope.get("exports", {}))
    mod_name = scope.get("module_name") or ""
    return {
        "label": scope["label"],
        "package_name": scope.get("package_name", ""),
        "entry": "" if relax_exports else scope.get("entry", ""),
        "prebundled": False if relax_exports else bool(scope.get("prebundled", False)),
        "module_name": mod_name if (mod_name and not relax_exports) else None,
        "exports": exports_map,
        "prebundle_dirs": list(scope.get("prebundle_dirs", [])) if is_prod_prebundled else [],
        "prebundle_files": list(scope.get("prebundle_files", [])) if is_prod_prebundled else [],
        "srcs": [] if is_prod_prebundled else list(scope.get("srcs", [])),
        "assets": list(scope.get("assets", [])),
        "direct_deps": list(scope["direct_deps"]) if scope.get("direct_deps") != None else None,
        "plugins": active_plugins,
        "plugin_inputs": [] if is_prod_prebundled else list(scope.get("plugin_inputs", [])),
        "module_types": {} if is_prod_prebundled else dict(scope.get("module_types", {})),
        "define": {} if is_prod_prebundled else dict(scope.get("define", {})),
        "jsx": "" if is_prod_prebundled else scope.get("jsx", ""),
        "jsx_import_source": "" if is_prod_prebundled else scope.get("jsx_import_source", ""),
        "jsx_factory": "" if is_prod_prebundled else scope.get("jsx_factory", ""),
        "jsx_fragment_factory": "" if is_prod_prebundled else scope.get("jsx_fragment_factory", ""),
    }

def collect_mode_scopes(scope_entries, mode, associate_labels = ()):
    """Collects serialized scopes and required `(plugin_id, owner_label)` pairs for `"prod"` or `"dev"`."""
    associate_set = {lbl: True for lbl in associate_labels}
    scopes = []
    required_plugins = []
    active_scope_indices = []
    for idx, entry in enumerate(scope_entries):
        s = entry["scope"]
        is_prod_pb = bool(entry.get("is_prod_prebundled", False))
        relax = s["label"] in associate_set
        scopes.append(
            serialize_scope(
                s,
                mode,
                is_prod_prebundled = is_prod_pb,
                relax_exports = relax,
            ),
        )
        if not is_prod_pb:
            active_scope_indices.append(idx)
            for p in s.get("plugins", []):
                if mode in p["modes"]:
                    required_plugins.append((p["plugin"], s["label"]))
    return {
        "scopes": scopes,
        "required_plugins": required_plugins,
        "active_scope_indices": active_scope_indices,
    }

def build_direct_prebundled_deps(direct_libs, associate_labels = ()):
    """Builds `direct_prebundled_deps` entries for non-associate prebundled dependencies."""
    associate_set = {lbl: True for lbl in associate_labels}
    out = []
    for lib in direct_libs:
        if lib["label"] in associate_set:
            continue
        exported_paths = sorted(dedupe_preserve_order(lib["exports"].values()))
        out.append({
            "label": lib["label"],
            "exported_short_paths": exported_paths,
            "prebundle_dir": lib["prebundle_dir_short_path"],
        })
    return out

def validate_cli_registry_specs(owner_label, dep_specs, direct_plugin_specs):
    """Validates composable `rolldown_cli` plugin registrations for duplicates and conflicts."""
    seen_direct = {}
    all_specs = {}
    ordered = []
    for spec in dep_specs:
        pid = spec["plugin"]
        prev = all_specs.get(pid)
        if prev != None and prev != spec["label"]:
            fail(
                "rolldown_cli(%s): conflicting plugin_id %r registered by both %s and %s" %
                (owner_label, pid, prev, spec["label"]),
            )
        if prev == None:
            all_specs[pid] = spec["label"]
            ordered.append(spec)
    for spec in direct_plugin_specs:
        pid = spec["plugin"]
        if pid in seen_direct:
            fail(
                "rolldown_cli(%s): duplicate plugin %r (%s) in `plugins`" %
                (owner_label, pid, spec["label"]),
            )
        seen_direct[pid] = spec["label"]
        prev = all_specs.get(pid)
        if prev != None and prev != spec["label"]:
            fail(
                "rolldown_cli(%s): conflicting plugin_id %r registered by both %s and %s" %
                (owner_label, pid, prev, spec["label"]),
            )
        if prev == None:
            all_specs[pid] = spec["label"]
            ordered.append(spec)
    return ordered
