"""Weld rules for npm packages, from a lockfile or a checked-out repository."""

load("//starlark:core.bzl", "npm_spec", _dep_ids = "dep_ids")
load("//starlark:npm.bzl", "npm_transitive")
load("//rules:library.bzl", "library_info")
load("//rules:providers.bzl", "LibrarySet", "NpmPackageInfo", "RolldownInfo", "label_id", "linkable")

def npm_directory_files(owner, package_json_path, package_json, srcs):
    """Maps checked-in package files relative to `package_json`, rejecting bad prefixes or collisions."""
    if package_json_path != "package.json" and not package_json_path.endswith("/package.json"):
        return None, "%s: `package_json` must be named `package.json`, got %r" % (owner, package_json_path)
    root = package_json_path.removesuffix("package.json")
    files = {"package.json": package_json}
    seen = {}
    for path, artifact in srcs:
        if root and not path.startswith(root):
            return None, "%s: source %r is outside package directory %r" % (owner, path, root)
        relative = path.removeprefix(root)
        if relative in seen:
            return None, "%s: duplicate package file %r" % (owner, relative)
        if relative == "package.json":
            if artifact != package_json:
                return None, "%s: source %r collides with `package_json`" % (owner, path)
            seen[relative] = True
            continue
        seen[relative] = True
        files[relative] = artifact
    return files, None

def _rolldown_npm_lib_impl(ctx):
    id = label_id(ctx.label)
    files, error = npm_directory_files(
        id,
        ctx.attrs.package_json.short_path,
        ctx.attrs.package_json,
        [(source.short_path, source) for source in ctx.attrs.srcs],
    )
    if error:
        fail(error)
    package = ctx.actions.copied_dir("package", files)
    spec = npm_spec(
        id = id,
        name = ctx.attrs.package_name or ctx.label.name,
        directory = package,
        deps = _dep_ids(id, [dep[RolldownInfo] for dep in ctx.attrs.deps]),
        exports = ctx.attrs.exports,
    )
    return [
        DefaultInfo(default_output = package),
        _package_info(ctx, spec),
        library_info(ctx, spec, [dep[RolldownInfo] for dep in ctx.attrs.deps]),
    ]

def _package_info(ctx, spec):
    return NpmPackageInfo(
        id = spec["id"],
        name = spec["name"],
        library = ctx.actions.tset(LibrarySet, value = linkable(spec)),
    )

_npm_directory = rule(
    doc = "An npm package from a directory with a `package.json`, such as a vendored repository.",
    impl = _rolldown_npm_lib_impl,
    attrs = {
        "package_json": attrs.source(),
        "srcs": attrs.list(attrs.source()),
        "package_name": attrs.string(default = ""),
        "deps": attrs.list(attrs.dep(providers = [RolldownInfo]), default = []),
        "exports": attrs.dict(attrs.string(), attrs.string(), default = {}),
    },
)

def _npm_package_impl(ctx):
    """Describes an unpacked package to the runner, without running any action."""
    id = label_id(ctx.label)
    dep_ids = {name: dep_id(id, dep) for name, dep in ctx.attrs.dep_ids.items()}
    spec = npm_spec(id, ctx.attrs.package_name, ctx.attrs.src, dep_ids)
    return [
        DefaultInfo(default_output = ctx.attrs.src),
        _package_info(ctx, spec),
    ]

_npm_package = rule(
    doc = "A single unpacked npm package without its dependencies.",
    impl = _npm_package_impl,
    attrs = {
        "package_name": attrs.string(),
        "src": attrs.source(),
        "dep_ids": attrs.dict(attrs.string(), attrs.string()),
    },
)

def _npm_package_set_impl(ctx):
    packages = [target[NpmPackageInfo] for target in ctx.attrs.packages]
    root = packages[0]
    libraries = ctx.actions.tset(LibrarySet, children = [package.library for package in packages])
    return [
        ctx.attrs.packages[0][DefaultInfo],
        root,
        RolldownInfo(
            id = root.id,
            name = ctx.attrs.import_name or root.name,
            surface = npm_spec(id = root.id, name = root.name, directory = "", deps = {}),
            libraries = libraries,
            typed_libraries = libraries,
        ),
    ]

_npm_package_set = rule(
    doc = "The first of `packages`, together with everything it depends on.",
    impl = _npm_package_set_impl,
    attrs = {
        "import_name": attrs.string(default = ""),
        "packages": attrs.list(attrs.dep(providers = [NpmPackageInfo])),
    },
)

def dep_id(owner, label):
    """The id of the target `label`, written in the repo of the target with the id `owner`."""
    repo = owner.split("//")[0]
    if label.startswith("//"):
        return repo + label
    raw = label.removeprefix("@")
    return "@" + raw if (not repo or repo.startswith("@")) else raw

def npm_target_name(name):
    """Sanitizes an npm package name, lockfile key, or tarball path into a valid Weld target name."""
    return name.replace("/", "__")

def validate_npm_lib(src, deps, transitive, attributes):
    """Returns an error string if the arguments of `rolldown_npm_lib` do not fit together."""
    local = [name for name in ["package_json", "srcs", "exports"] if name in attributes]
    if src and local:
        return "`src` cannot be combined with `%s`" % "`, `".join(local)
    if src and deps and not isinstance(deps, dict):
        return "with `src`, `deps` must be a dict from import name to target"
    if not src and "package_json" not in attributes:
        return "set either `src`, or `package_json` and `srcs`"
    if not src and (isinstance(deps, dict) or transitive):
        return "with `package_json`, `deps` must be a list, and `transitive` is not used"
    return None

def rolldown_npm_lib(
        name,
        src = None,
        transitive = [],
        deps = [],
        visibility = [],
        **kwargs):
    """Declares an npm package.

    Args:
      name: Target name.
      src: Target of the unpacked package, such as an `http_archive`. Without it, `package_json` and
        `srcs` name the files of a package that is checked in.
      transitive: Indirect dependencies, needed only with `src`.
      deps: Dependencies and peer dependencies; with `src`, a dict from import name to target.
      visibility: Visibility of the package.
      **kwargs: `package_name` (import name; defaults to the target name), and without `src` also
        `exports` (subpath to file, for entries whose `package.json` target is not checked in).
    """
    error = validate_npm_lib(src, deps, transitive, kwargs)
    if error:
        fail("%s: %s" % (name, error))
    if not src:
        _npm_directory(
            name = name + _PACKAGE,
            package_name = kwargs.pop("package_name", name),
            deps = deps,
            visibility = visibility,
            **kwargs
        )
        # Alias the public target to `_package` so `package_label` matches its physical id.
        alias(
            name = name,
            actual = ":" + name + _PACKAGE,
            visibility = visibility,
        )
        return
    dep_labels = {import_name: package_label(dep) for import_name, dep in dict(deps).items()}
    _npm_package(
        name = name + _PACKAGE,
        package_name = kwargs.pop("package_name", name),
        src = src,
        dep_ids = dep_labels,
        visibility = visibility,
    )
    packages = [package_label(":" + name)] + dep_labels.values()
    packages += [package_label(dep) for dep in transitive]
    _npm_package_set(
        name = name,
        packages = {label: None for label in packages}.keys(),
        visibility = visibility,
        **kwargs
    )

# Suffix of the target that holds a package's files without its dependencies.
_PACKAGE = "_package"

def package_label(target):
    """The files target behind a `//package:name`, `//package`, or `:name` label."""
    if ":" not in target:
        target += ":" + target.rsplit("/", 1)[-1]
    return (target if "//" in target.split(":", 1)[0] else "//" + package_name() + target) + _PACKAGE

def _tarball_file_impl(ctx):
    return [DefaultInfo(default_output = ctx.attrs.src)]

_tarball_file = rule(impl = _tarball_file_impl, attrs = {"src": attrs.source()})

def npm_tarball_files(files):
    """Makes tarballs checked into a store available to its packages."""
    for file in files:
        _tarball_file(name = npm_target_name(file), src = file, visibility = ["PUBLIC"])

def _extract_archive_impl(ctx):
    out = ctx.actions.declare_output(ctx.label.name, dir = True)
    if ctx.attrs.strip_prefix:
        ctx.actions.extract_archive(
            out,
            ctx.attrs.src,
            format = "tar.gz",
            strip_prefix = ctx.attrs.strip_prefix,
        )
    else:
        ctx.actions.extract_archive(
            out,
            ctx.attrs.src,
            format = "tar.gz",
        )
    return [DefaultInfo(default_output = out)]

extract_archive = rule(
    doc = "Extracts a local `.tar.gz` archive into a directory output.",
    impl = _extract_archive_impl,
    attrs = {
        "src": attrs.source(),
        "strip_prefix": attrs.option(attrs.string(), default = None),
    },
)

def npm_packages(lock):
    """Declares a target per direct dependency, named after its sanitized import name.

    Args:
      lock: Output of `rolldown-npm lock`, loaded with `load(":npm_lock.json", lock = "value")`.
    """
    packages = lock["packages"]
    for key, package in packages.items():
        safe_key = npm_target_name(key)
        archive = safe_key + ".tgz"
        missing = [name for name in ["sha256", "size_bytes", "strip_prefix"] if package.get(name) == None]
        if missing:
            fail("%s has no `%s`; run `rolldown-npm lock` again" % (key, "`, `".join(missing)))
        # Empty when the package is not in a directory.
        strip_prefix = package["strip_prefix"] or None
        extra = {"strip_prefix": strip_prefix} if strip_prefix else {}
        if package["url"].startswith("file:"):
            extract_archive(
                name = archive,
                src = package["url"].removeprefix("file:"),
                **extra
            )
        else:
            http_archive(
                name = archive,
                sha256 = package["sha256"],
                size_bytes = package["size_bytes"],
                urls = [package["url"]],
                **extra
            )
        _npm_package(
            name = safe_key + _PACKAGE,
            package_name = package["name"],
            src = ":" + archive,
            dep_ids = {dep_name: package_label(":" + npm_target_name(dep)) for dep_name, dep in package["deps"].items()},
        )
    for name, key in lock["direct"].items():
        _npm_package_set(
            name = npm_target_name(name),
            import_name = name,
            packages = [package_label(":" + npm_target_name(dep)) for dep in npm_transitive(packages, key)],
            visibility = ["PUBLIC"],
        )

def _npm_lock_test_impl(ctx):
    command = cmd_args(
        ctx.attrs._npm[RunInfo],
        ["lock", ctx.attrs.lockfile, "--out", ctx.attrs.generated, "--check"],
    )
    return [
        DefaultInfo(),
        TestInfo(
            name = ctx.label.name,
            command = command,
            run_from_project_root = True,
        ),
    ]

npm_lock_test = rule(
    doc = "Fails when `generated` is not what `rolldown-npm lock` makes from `lockfile`.",
    impl = _npm_lock_test_impl,
    attrs = {
        "lockfile": attrs.source(),
        "generated": attrs.source(),
        "_npm": attrs.exec_dep(default = "@rules_rolldown//npm:rolldown-npm", providers = [RunInfo]),
    },
    is_test = True,
)
