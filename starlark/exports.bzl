# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Pure-Starlark exports, path normalization, and file classification helpers."""

CODE_EXTENSIONS = ("ts", "tsx", "js", "jsx", "mts", "mjs", "cjs", "json")
CODE_ONLY_EXTENSIONS = ("ts", "tsx", "js", "jsx", "mts", "mjs", "cjs", "cts")
CODE_EXPORT_EXTENSIONS = (".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".cjs")
FORBIDDEN_CTS_EXTS = (".cts", ".d.cts")
FORBIDDEN_ASSET_CODE_EXTS = (
    ".ts",
    ".tsx",
    ".js",
    ".jsx",
    ".mts",
    ".mjs",
    ".cjs",
    ".cts",
    ".d.ts",
    ".d.mts",
)
DATA_ASSET_EXTENSIONS = (
    "css",
    "scss",
    "sass",
    "less",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "ico",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "md",
    "html",
    "txt",
    "wasm",
    "json",
    "yaml",
    "yml",
)
ASSET_SKIP_BASENAMES = (
    "tsconfig.json",
    "package.json",
    "LICENSE",
    "NOTICE",
    "AUTHORS",
    "OWNERS",
)

def is_dts_path(path):
    """Returns True if `path` ends with `.d.ts` or `.d.mts`."""
    lower = path.lower()
    return lower.endswith(".d.ts") or lower.endswith(".d.mts")

def is_css_path(path):
    """Returns True if `path` ends with `.css`."""
    return path.lower().endswith(".css")

def is_code_export_path(short_path):
    """Returns True if `short_path` is a runtime JS/TS module file."""
    lower = short_path.lower()
    if is_dts_path(lower) or lower.endswith(".d.cts"):
        return False
    return any([lower.endswith(ext) for ext in CODE_EXPORT_EXTENSIONS])

def has_forbidden_cts_ext(path):
    """Returns True if `path` uses unsupported `.cts` or `.d.cts` extensions."""
    lower = path.lower()
    return any([lower.endswith(ext) for ext in FORBIDDEN_CTS_EXTS])

def has_forbidden_asset_code_ext(path):
    """Returns True if `path` is a JS/TS/declaration code file forbidden in `assets`."""
    lower = path.lower()
    return any([lower.endswith(ext) for ext in FORBIDDEN_ASSET_CODE_EXTS])

def strip_code_ext(path):
    """Strips known JS/TS/declaration extensions from a workspace-relative path."""
    for suffix in (".d.mts", ".d.ts", ".tsx", ".ts", ".mts", ".jsx", ".js", ".mjs", ".cjs"):
        if path.endswith(suffix):
            return path[:-len(suffix)]
    return path

def normalize_path(path):
    """Normalizes `.` and `..` segments in a slash-separated relative path."""
    out = []
    for seg in path.split("/"):
        if not seg or seg == ".":
            continue
        if seg == ".." and out and out[-1] != "..":
            out.pop()
        else:
            out.append(seg)
    return "/".join(out)

def prebundle_entry_stem(short_path, package_name):
    """Computes deterministic package-relative entry stem inside `<name>_prebundle/`."""
    clean = short_path.lstrip("/")
    if clean.startswith("./"):
        clean = clean[2:]
    pkg = package_name.strip("/")
    if pkg and clean.startswith(pkg + "/"):
        rel = clean[len(pkg) + 1:]
    else:
        rel = clean
    return strip_code_ext(rel)

def validate_export_key(owner, key):
    """Validates an exact npm-style `exports` subpath key (`"."` or `"./<subpath>"`, no `*`)."""
    if type(key) != "string":
        fail("%s: invalid `exports` key %r (expected string)" % (owner, key))
    if key == ".":
        return
    if not key.startswith("./") or key == "./":
        fail("%s: invalid `exports` key %r (must be \".\" or \"./<subpath>\")" % (owner, key))
    if "*" in key:
        fail("%s: wildcard `exports` key %r is forbidden (use explicit subpaths)" % (owner, key))
    if key.endswith("/") or "//" in key:
        fail("%s: invalid `exports` key %r (trailing or empty path segment)" % (owner, key))
    for seg in key[2:].split("/"):
        if seg in ("", ".", ".."):
            fail("%s: invalid `exports` key %r (`.` or `..` segments are not allowed)" % (owner, key))

def lower_exports_dict(owner, exports, srcs = None, prebundle = False):
    """Validates and lowers `exports` into parallel lists for Bazel/Buck2 attributes.

    When `prebundle = True` and `exports == None` and `len(srcs) == 1`, conveniently
    auto-infers `{"." : srcs[0]}`.
    """
    effective = exports
    if effective == None and prebundle and srcs and len(srcs) == 1:
        effective = {".": srcs[0]}
    if effective == None:
        return {"keys": [], "targets": [], "target_indices": []}
    if type(effective) != "dict":
        fail("%s: `exports` must be a dict mapping subpath to file label, got %r" % (owner, effective))
    if not effective:
        fail("%s: `exports` must not be empty when specified (omit `exports` for unrestricted direct files)" % owner)
    keys = []
    targets = []
    target_indices = []
    index_by_target = {}
    for k in sorted(effective.keys()):
        validate_export_key(owner, k)
        v = effective[k]
        if type(v) != "string" or not v.strip():
            fail("%s: `exports[%r]` must be a non-empty file label string, got %r" % (owner, k, v))
        keys.append(k)
        idx = index_by_target.get(v)
        if idx == None:
            idx = len(targets)
            index_by_target[v] = idx
            targets.append(v)
        target_indices.append(idx)
    return {
        "keys": keys,
        "targets": targets,
        "target_indices": target_indices,
    }

def build_export_entry_map(owner_label, resolved_exports, package_name):
    """Maps each exported code `short_path` to `<stem>.mjs` inside `<name>_prebundle/`."""
    export_entry_map = {}
    seen_stems = {}
    for key in sorted(resolved_exports.keys()):
        sp = resolved_exports[key]
        if not is_code_export_path(sp):
            continue
        if sp in export_entry_map:
            continue
        stem = prebundle_entry_stem(sp, package_name)
        prev = seen_stems.get(stem)
        if prev != None and prev != sp:
            fail(
                "%s: colliding prebundle entry stem '%s.mjs' for %r and %r" %
                (owner_label, stem, prev, sp),
            )
        seen_stems[stem] = sp
        export_entry_map[sp] = stem + ".mjs"
    if not export_entry_map:
        fail("%s: `rolldown_lib(prebundle = True)` requires `exports` with at least one code export" % owner_label)
    return export_entry_map

def file_rel_path(short_path, pkg_prefix, workspace_name = ""):
    """Returns served/output path relative to `pkg_prefix`."""
    if short_path.startswith("../"):
        return "external/" + short_path[3:]
    if pkg_prefix and short_path.startswith(pkg_prefix):
        return short_path[len(pkg_prefix):]
    ws = workspace_name.strip("/") if workspace_name else ""
    return (ws + "/" + short_path) if ws else short_path

def resolve_entry_short_path(pkg, workspace_name, entry, candidate_short_paths):
    """Resolves a package-relative or workspace-prefixed `entry` against candidate short paths."""
    raw = entry.strip().lstrip(":").lstrip("/")
    ws_prefix = (workspace_name.strip("/") + "/") if workspace_name else ""
    if ws_prefix and raw.startswith(ws_prefix):
        return raw[len(ws_prefix):]
    pkg_candidate = (pkg + "/" + raw).lstrip("/") if pkg else raw
    for sp in candidate_short_paths:
        if sp == pkg_candidate or sp == raw:
            return sp
    return pkg_candidate

def dedupe_ts_over_js_records(records):
    """Removes `.js` entries shadowed by `.ts`/`.tsx` entries with the same stem."""
    ts_stems = {}
    for r in records:
        ext = r["extension"]
        if ext in ("ts", "tsx"):
            ts_stems[r["short_path"][:-len(ext)]] = True
    return [
        r
        for r in records
        if not (r["extension"] == "js" and r["short_path"][:-len("js")] in ts_stems)
    ]
