"""Buck2 rules for npm packages, from a lockfile or a checked-out repository."""

load("//buck2:library.bzl", "library_info")
load("//buck2:providers.bzl", "LibrarySet", "NpmPackageInfo", "RolldownInfo", "label_id")
load("//buck2:toolchain.bzl", "RolldownToolchainInfo", "rolldown_toolchain_dep")
load("//starlark:core.bzl", "npm_spec", _dep_ids = "dep_ids")
load("//starlark:npm.bzl", "npm_transitive")

def _rolldown_npm_lib_impl(ctx):
    root = ctx.attrs.package_json.short_path.removesuffix("package.json")
    files = {source.short_path.removeprefix(root): source for source in ctx.attrs.srcs}
    package = ctx.actions.symlinked_dir(
        "package",
        files | {"package.json": ctx.attrs.package_json},
    )
    id = label_id(ctx.label)
    spec = npm_spec(
        id = id,
        name = ctx.attrs.package_name or ctx.label.name,
        directory = package,
        deps = _dep_ids(id, [dep[RolldownInfo] for dep in ctx.attrs.deps]),
        exports = ctx.attrs.exports,
    )
    return [DefaultInfo(default_output = package), library_info(ctx, spec, ctx.attrs.deps)]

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
    """Unpacks one npm tarball into a directory artifact and returns `NpmPackageInfo`."""
    tarball = ctx.attrs.tarball
    if not tarball:
        if ctx.attrs.sha256:
            # Native `download_file` declares the content digest upfront so Buck2 can satisfy
            # the tarball (and downstream `npm_unpack` actions) directly from an REAPI cache
            # on a fresh runner without executing a local download. Content-based paths require
            # both `sha256` and `size_bytes` so Buck2 knows the full CAS digest ahead of time.
            tarball = ctx.actions.download_file(
                "package.tgz",
                ctx.attrs.url,
                sha256 = ctx.attrs.sha256,
                size_bytes = ctx.attrs.size_bytes,
                has_content_based_path = ctx.attrs.size_bytes != None,
            )
        else:
            # Backwards-compatible fallback when a target only records a sha512 `integrity` hash.
            tarball = ctx.actions.declare_output("package.tgz")
            ctx.actions.run(
                cmd_args(
                    "curl",
                    "-fsSL",
                    "--proto",
                    "=http,https",
                    "--proto-redir",
                    "=http,https",
                    "--connect-timeout",
                    "30",
                    "--max-time",
                    "300",
                    "-o",
                    tarball.as_output(),
                    "--",
                    ctx.attrs.url,
                ),
                category = "npm_download",
                local_only = True,
            )
    package = ctx.actions.declare_output("package", dir = True)
    ctx.actions.run(
        cmd_args(
            ctx.attrs._toolchain[RolldownToolchainInfo].runner,
            ["npm-unpack", "--integrity", ctx.attrs.integrity, "--tarball"],
            tarball,
            "--out",
            package.as_output(),
        ),
        category = "npm_unpack",
    )
    id = label_id(ctx.label)
    cell = id.split("//")[0]
    dep_ids = {
        name: cell + dep if dep.startswith("//") else dep
        for name, dep in ctx.attrs.dep_ids.items()
    }
    spec = npm_spec(id, ctx.attrs.package_name, package, dep_ids)
    return [
        DefaultInfo(default_output = package),
        NpmPackageInfo(
            id = id,
            name = ctx.attrs.package_name,
            library = ctx.actions.tset(LibrarySet, value = struct(spec = spec, compiled = {})),
        ),
    ]

_npm_package = rule(
    doc = "Downloads (when remote) and unpacks a single npm package without its dependencies.",
    impl = _npm_package_impl,
    attrs = {
        "package_name": attrs.string(),
        "url": attrs.string(default = ""),
        "tarball": attrs.option(attrs.source(), default = None),
        "integrity": attrs.string(),
        "sha256": attrs.string(default = ""),
        "size_bytes": attrs.option(attrs.int(), default = None),
        "dep_ids": attrs.dict(attrs.string(), attrs.string()),
        "_toolchain": rolldown_toolchain_dep(),
    },
)

def _npm_package_set_impl(ctx):
    packages = [target[NpmPackageInfo] for target in ctx.attrs.packages]
    root = packages[0]
    libraries = ctx.actions.tset(LibrarySet, children = [package.library for package in packages])
    return [
        ctx.attrs.packages[0][DefaultInfo],
        RolldownInfo(
            id = root.id,
            name = root.name,
            surface = npm_spec(id = root.id, name = root.name, directory = "", deps = {}),
            libraries = libraries,
            typed_libraries = libraries,
        ),
    ]

_npm_package_set = rule(
    impl = _npm_package_set_impl,
    attrs = {"packages": attrs.list(attrs.dep(providers = [NpmPackageInfo]))},
)

def rolldown_npm_lib(
        name,
        tarball = None,
        url = "",
        integrity = None,
        sha256 = None,
        size_bytes = None,
        transitive = [],
        deps = [],
        visibility = [],
        **kwargs):
    """Declares an npm package from a local directory, checked-in tarball, or remote URL.

    When `url` and `sha256` (optionally with `size_bytes`) are set, Buck2 fetches the archive via
    native `ctx.actions.download_file` so remote caches can skip re-downloading it.
    """
    if not (tarball or url):
        _npm_directory(name = name, deps = deps, visibility = visibility, **kwargs)
        return
    dep_labels = {import_name: _package_label(dep) for import_name, dep in dict(deps).items()}
    _npm_package(
        name = name + _PACKAGE,
        package_name = kwargs.pop("package_name", name),
        tarball = tarball,
        url = url,
        integrity = integrity,
        sha256 = sha256 or "",
        size_bytes = size_bytes,
        dep_ids = dep_labels,
        visibility = visibility,
    )
    packages = [_package_label(":" + name)] + dep_labels.values()
    packages += [_package_label(dep) for dep in transitive]
    _npm_package_set(
        name = name,
        packages = {label: None for label in packages}.keys(),
        visibility = visibility,
        **kwargs
    )

# Suffix of the target that holds a package's files without its dependencies.
_PACKAGE = "_package"

def _package_label(target):
    """The files target behind a `//package:name` or `:name` label."""
    package = target.split(":")[0]
    return (target if package else "//" + package_name() + target) + _PACKAGE

def _npm_alias_impl(ctx):
    info = ctx.attrs.package[RolldownInfo]
    return [
        ctx.attrs.package[DefaultInfo],
        RolldownInfo(
            id = info.id,
            name = ctx.attrs.import_name,
            surface = info.surface,
            libraries = info.libraries,
            typed_libraries = info.typed_libraries,
        ),
    ]

npm_alias = rule(
    doc = "The default version of a package, under the name that code imports.",
    impl = _npm_alias_impl,
    attrs = {
        "import_name": attrs.string(),
        "package": attrs.dep(providers = [RolldownInfo]),
    },
)

def _tarball_file_impl(ctx):
    return [DefaultInfo(default_output = ctx.attrs.src)]

_tarball_file = rule(impl = _tarball_file_impl, attrs = {"src": attrs.source()})

def npm_tarball_files(files):
    """Makes tarballs checked into a store available to its packages."""
    for file in files:
        _tarball_file(name = file, src = file, visibility = ["PUBLIC"])

def npm_packages(lock):
    """Declares a target per direct dependency, named after its import name.

    Args:
      lock: Output of `rolldown-npm lock`, loaded with `load(":npm_lock.json", lock = "value")`.
    """
    packages = lock["packages"]
    for key, package in packages.items():
        url = package["url"]
        is_file = url.startswith("file:")
        rolldown_npm_lib(
            name = key,
            package_name = package["name"],
            url = "" if is_file else url,
            tarball = url.removeprefix("file:") if is_file else None,
            integrity = package["integrity"],
            sha256 = "" if is_file else (package.get("sha256") or ""),
            size_bytes = None if is_file else package.get("size_bytes"),
            deps = {name: ":" + dep for name, dep in package["deps"].items()},
            transitive = [":" + dep for dep in npm_transitive(packages, key)],
        )
    for name, key in lock["direct"].items():
        npm_alias(name = name, import_name = name, package = ":" + key, visibility = ["PUBLIC"])
