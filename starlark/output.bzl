"""Options for how a bundle is written, and their validation.

The constructors return structs with a `kind`, so that a value given to the wrong attribute fails.
"""

SOURCEMAPS = ["file", "inline", "hidden"]

_LIMITS = [
    "min_size",
    "max_size",
    "min_module_size",
    "max_module_size",
    "min_share_count",
    "include_dependencies_recursively",
]
_NAME_PLACEHOLDERS = ["name", "hash"]
_ASSET_PLACEHOLDERS = _NAME_PLACEHOLDERS + ["ext", "extname"]
_CODE_EXTENSIONS = [".js", ".mjs", ".cjs"]

def minify_options(
        mangle = True,
        compress = True,
        whitespace = True,
        legal_comments = True,
        drop_console = False,
        drop_labels = [],
        pure_functions = [],
        pure_property_reads = False,
        pure_globals = False):
    """How to minify, for `minify`.

    Args:
      mangle: Whether to shorten names.
      compress: Whether to rewrite code to shorter forms.
      whitespace: Whether to remove whitespace.
      legal_comments: Whether to keep comments such as `/*! … */` and `@license`.
      drop_console: Whether to remove calls of `console`.
      drop_labels: Labels whose statements are removed, such as `DEV` for `DEV: check();`.
      pure_functions: Functions whose calls are removed when nothing uses the result.
      pure_property_reads: Whether to remove unused property reads, although a getter could run.
      pure_globals: Whether to remove unused mentions of globals, although one could be missing.
    """
    return struct(
        kind = "minify_options",
        mangle = mangle,
        compress = compress,
        whitespace = whitespace,
        legal_comments = legal_comments,
        drop_console = drop_console,
        drop_labels = drop_labels,
        pure_functions = pure_functions,
        pure_property_reads = pure_property_reads,
        pure_globals = pure_globals,
    )

def chunk_group(
        name,
        packages = [],
        files = [],
        priority = None,
        entries_aware = None,
        entries_aware_merge_threshold = None,
        min_size = None,
        max_size = None,
        min_module_size = None,
        max_module_size = None,
        min_share_count = None,
        include_dependencies_recursively = None):
    """Modules that go into one chunk, for `code_splitting`. Sizes are in bytes.

    Args:
      name: Name of the chunk.
      packages: Globs of npm package names, such as `react` or `@app/*`.
      files: Globs of library files, as paths from the root of the repository. Without `packages` and
        `files`, a group has all modules.
      priority: The group with the highest number gets a module that several match.
      entries_aware: Whether modules needed by different entries go into different chunks.
      entries_aware_merge_threshold: Size below which chunks made by `entries_aware` are merged.
      min_size: Size below which the chunk is not created.
      max_size: Size above which the chunk is split.
      min_module_size: Size below which a module is left out.
      max_module_size: Size above which a module is left out.
      min_share_count: Number of entries that need a module before it is in the group.
      include_dependencies_recursively: Whether what a module imports joins its group; true by
        default. Without it, entries may get additional exports.
    """
    return struct(
        kind = "chunk_group",
        name = name,
        packages = packages,
        files = files,
        priority = priority,
        entries_aware = entries_aware,
        entries_aware_merge_threshold = entries_aware_merge_threshold,
        min_size = min_size,
        max_size = max_size,
        min_module_size = min_module_size,
        max_module_size = max_module_size,
        min_share_count = min_share_count,
        include_dependencies_recursively = include_dependencies_recursively,
    )

def code_splitting(
        groups,
        min_size = None,
        max_size = None,
        min_module_size = None,
        max_module_size = None,
        min_share_count = None,
        include_dependencies_recursively = None):
    """Which modules share chunks, for `code_splitting`.

    Args:
      groups: List of `chunk_group`.
      min_size: Like the other arguments, applies to groups that do not set it; see `chunk_group`.
      max_size: See `min_size`.
      min_module_size: See `min_size`.
      max_module_size: See `min_size`.
      min_share_count: See `min_size`.
      include_dependencies_recursively: See `min_size`.
    """
    return struct(
        kind = "code_splitting",
        groups = groups,
        min_size = min_size,
        max_size = max_size,
        min_module_size = min_module_size,
        max_module_size = max_module_size,
        min_share_count = min_share_count,
        include_dependencies_recursively = include_dependencies_recursively,
    )

def filenames(entry = None, chunk = None, asset = None, stylesheet = None, stylesheet_chunk = None):
    """Templates of output paths, for `filenames`.

    Args:
      entry: Path of an entry; `[name].mjs` by default, with the extension of the bundle's format.
        May contain `[hash]`, or `[hash:6]` for a shorter one.
      chunk: Path of other JavaScript, with the same placeholders.
      asset: Path of a copied file, which may also contain `[ext]`, or `[extname]` with the dot.
      stylesheet: Path of the CSS of an entry; `[name].css` by default.
      stylesheet_chunk: Path of CSS that entries share or that dynamic imports load, with a `[hash]`.
    """
    return struct(
        kind = "filenames",
        entry = entry,
        chunk = chunk,
        asset = asset,
        stylesheet = stylesheet,
        stylesheet_chunk = stylesheet_chunk,
    )

def html_page(title = "App", entries = None, template = None):
    """A page of a bundle, for `pages` of `html_plugin`.

    Args:
      title: Title of the page.
      entries: Output names of the entries to load; all by default.
      template: Page to add tags to instead of an empty one; it must contain `</head>`.
    """
    return struct(kind = "html_page", title = title, entries = entries, template = template)

def html_error(pages):
    """Returns why `pages`, output path to `html_page`, are invalid, or `None`."""
    if not pages:
        return "`pages` is empty"
    for path, page in pages.items():
        if not _is_output_path(path) or not path.endswith(".html"):
            return "%r is not a path of an `.html` file inside the output" % path
        if type(page) != "struct" or getattr(page, "kind", None) != "html_page":
            return "%r needs `html_page(...)`" % path
        if page.entries == []:
            return "%r has no `entries`" % path
    return None

def html_options(public_path, pages):
    """Options of the built-in `html` plugin, which finds templates by the path of the page."""
    return {
        "public_path": public_path,
        "pages": {
            path: {"title": page.title} | ({} if page.entries == None else {"entries": page.entries})
            for path, page in pages.items()
        },
    }

def dev_plugins(uses, title, static_files):
    """Adapts the bundle plugins of a bundle to a local server.

    Args:
      uses: Results of `plugin_use`.
      title: Title of the page that is added if there is no other.
      static_files: Output path to file. A directory for `.` may contain a page.

    Returns:
      The plugins, and the URL path of the directory to serve the bundle from.
    """
    page = [use for use in uses if use["name"] == "html"]
    if not page:
        if "index.html" in static_files or "." in static_files:
            return uses, "/"
        options = html_options("/", {"index.html": html_page(title = title)})
        return uses + [{"name": "html", "modes": ["development"], "options": options}], "/"
    public_path = page[0]["options"]["public_path"]
    if "//" in public_path:
        # Files that are meant for another server come from this one.
        local = page[0] | {"options": page[0]["options"] | {"public_path": "/"}}
        return [local if use["name"] == "html" else use for use in uses], "/"
    return uses, (public_path.rstrip("/") + "/" if public_path.startswith("/") else "/")

def static_files_error(static_files):
    """Returns why `static_files`, output path to source, has invalid keys, or `None`."""
    for path in static_files:
        if path != "." and not _is_output_path(path):
            return "static file path %r must be `.` or a path inside the output" % path
    return None

def output_error(
        mode,
        platform,
        format,
        entries,
        minify,
        sourcemap,
        code_splitting,
        filenames,
        single_file,
        static_files = {},
        **_):
    """Returns why the output options of a bundle do not fit together, or `None`.

    Args:
      mode: `development` or `production`.
      platform: `browser`, `node`, or `neutral`.
      format: `esm`, `cjs`, or `iife`.
      entries: Names of the entries.
      minify: `None`, a bool, or the fields of `minify_options`.
      sourcemap: A bool or one of `SOURCEMAPS`.
      code_splitting: `None` or the fields of `code_splitting`.
      filenames: `None` or the fields of `filenames`.
      single_file: Whether dynamic imports are inlined.
      static_files: Output path to source file or directory.
    """
    for name, value, kind in [
        ("minify", minify, "minify_options"),
        ("code_splitting", code_splitting, "code_splitting"),
        ("filenames", filenames, "filenames"),
    ]:
        if value == None or (name == "minify" and type(value) == "bool"):
            continue
        if type(value) != "dict":
            expected = "a bool or `%s(...)`" % kind if name == "minify" else "`%s(...)`" % kind
            return "`%s` must be %s, got %s" % (name, expected, type(value))
        if value.get("kind") != kind:
            got = "`%s(...)`" % value["kind"] if "kind" in value else repr(value)
            return "`%s` needs `%s(...)`, got %s" % (name, kind, got)
    if type(minify) == "dict" and not minify["legal_comments"] and not minify["whitespace"]:
        return "`legal_comments = False` has no effect with `whitespace = False`"
    if type(minify) == "dict" and minify["drop_console"] and not minify["compress"]:
        return "`drop_console = True` has no effect with `compress = False`"
    if sourcemap not in [True, False] + SOURCEMAPS:
        return "`sourcemap` must be a bool or one of file, inline, hidden, got %r" % sourcemap
    for entry in entries:
        if not _is_output_path(entry):
            return "entry name %r is not a path inside the output" % entry
    is_single = "`single_file`" if single_file else "`format = \"iife\"`" if format == "iife" else None
    if is_single and len(entries) > 1:
        return "%s puts all code in one file, but there are %d entries" % (is_single, len(entries))
    if is_single and code_splitting:
        return "%s puts all code in one file, so `code_splitting` has no effect" % is_single
    return (
        static_files_error(static_files)
        or (code_splitting and _code_splitting_error(code_splitting))
        or (filenames and _filenames_error(filenames, entries, is_single))
        or None
    )

def _code_splitting_error(splitting):
    if not splitting["groups"]:
        return "`code_splitting` has no `groups`"
    names = []
    for group in splitting["groups"]:
        if group.get("kind") != "chunk_group":
            return "`groups` must contain `chunk_group(...)`"
        name = group["name"]
        if not _is_output_path(name) or "[" in name:
            return "chunk group name %r is not a path inside the output" % name
        if name in names:
            return "two chunk groups are called %r" % name
        names.append(name)
        if group["entries_aware_merge_threshold"] != None and not group["entries_aware"]:
            return "chunk group %r: `entries_aware_merge_threshold` needs `entries_aware`" % name
    for limits in [splitting] + splitting["groups"]:
        for name in _LIMITS[:-1]:
            if limits[name] != None and limits[name] < 0:
                return "`%s` is negative" % name
        for kind in ["size", "module_size"]:
            smallest, largest = limits["min_" + kind], limits["max_" + kind]
            if smallest != None and largest != None and smallest > largest:
                return "`min_%s` is larger than `max_%s`" % (kind, kind)
    return None

def _filenames_error(filenames, entries, is_single):
    if is_single and filenames["chunk"]:
        return "%s puts all code in one file, so `filenames(chunk = ...)` has no effect" % is_single
    for name in ["entry", "chunk", "asset", "stylesheet", "stylesheet_chunk"]:
        template = filenames[name]
        if template == None:
            continue
        owner = "`filenames(%s = %r)`" % (name, template)
        if not _is_output_path(template):
            return owner + " is not a path inside the output"
        allowed = _ASSET_PLACEHOLDERS if name == "asset" else _NAME_PLACEHOLDERS
        placeholders = [part.split("]")[0] for part in template.split("[")[1:]]
        for placeholder in placeholders:
            base, _, length = placeholder.partition(":")
            is_valid = base in allowed and (not length or (base == "hash" and length.isdigit()))
            if not is_valid:
                return "%s: `[%s]` is not one of %s" % (owner, placeholder, ", ".join(["`[%s]`" % item for item in allowed]))
        extensions = {"asset": [""], "chunk": _CODE_EXTENSIONS, "entry": _CODE_EXTENSIONS}.get(name, [".css"])
        if not any([template.endswith(extension) for extension in extensions]):
            return "%s must end with %s" % (owner, ", ".join(["`%s`" % extension for extension in extensions]))
        has_hash = any([item.startswith("hash") for item in placeholders])
        if name == "stylesheet_chunk" and not has_hash:
            return owner + " needs `[hash]`, as several files can have the same name"
        has_name = "name" in placeholders or has_hash
        if not has_name and (name not in ["entry", "stylesheet"] or len(entries) > 1):
            return owner + " gives every file the same name; add `[name]` or `[hash]`"
    return None

def _is_output_path(path):
    parts = path.split("/")
    return "" not in parts and "." not in parts and ".." not in parts and "\\" not in path

def output_fields(
        mode,
        platform,
        minify,
        sourcemap,
        code_splitting,
        filenames,
        keep_names,
        entry_exports,
        **_):
    """The fields of a bundle spec that valid output options lead to, with defaults filled in.

    Args:
      mode: See `output_error`.
      platform: See `output_error`.
      minify: See `output_error`; `None` minifies production bundles.
      sourcemap: See `output_error`.
      code_splitting: See `output_error`.
      filenames: See `output_error`.
      keep_names: Whether functions and classes keep their `name`; `None` does so on Node.
      entry_exports: Whether entries keep unused exports; `None` does so except in browsers.
    """
    return {
        "minify": mode == "production" if minify == None else _without_kind(minify),
        "sourcemap": {False: None, True: "file"}.get(sourcemap, sourcemap),
        "code_splitting": code_splitting and _without_kind(code_splitting) | {
            "groups": [_without_kind(group) for group in code_splitting["groups"]],
        },
        "filenames": _without_kind(filenames) if filenames else {},
        "keep_names": platform == "node" if keep_names == None else keep_names,
        "drop_entry_exports": platform == "browser" if entry_exports == None else not entry_exports,
    }

def _without_kind(options):
    if type(options) != "dict":
        return options
    return {name: value for name, value in options.items() if name != "kind" and value != None}

def entry_outputs(format, entries, filenames, sourcemap, stable_stylesheets = False, pages = []):
    """Output files whose paths are known before building, such as `app.mjs`.

    Args:
      format: `esm`, `cjs`, or `iife`.
      entries: Names of the entries.
      filenames: See `output_error`.
      sourcemap: See `output_error`.
      stable_stylesheets: Whether every entry has a stylesheet, even if it is empty.
      pages: Pages that a plugin writes.
    """
    extension = {"cjs": "cjs", "esm": "mjs", "iife": "js"}[format]
    template = (filenames and filenames["entry"]) or "[name]." + extension
    scripts = [] if "[hash" in template else [template.replace("[name]", entry) for entry in entries]
    maps = [script + ".map" for script in scripts] if sourcemap in [True, "file", "hidden"] else []
    style_template = (filenames and filenames["stylesheet"]) or "[name].css"
    has_known_styles = stable_stylesheets and "[hash" not in style_template
    styles = [style_template.replace("[name]", entry) for entry in entries] if has_known_styles else []
    return {path: None for path in scripts + maps + styles + list(pages)}.keys()
