"""Bazel rules for npm packages, from a lockfile or a checked-out repository."""

load("//bazel:cli.bzl", "CLI")
load("//bazel:library.bzl", "link_info")
load("//bazel:providers.bzl", "NpmPackageInfo", "RolldownInfo", "label_id")
load("//starlark:core.bzl", "MODES", "dep_ids", "npm_spec")
load("//starlark:npm.bzl", "npm_transitive")

def _rolldown_npm_lib_impl(ctx):
    files = [ctx.file.package_json] + ctx.files.srcs
    spec = npm_spec(
        id = label_id(ctx.label),
        name = ctx.attr.package_name or ctx.label.name,
        directory = ctx.file.package_json.dirname,
        deps = dep_ids(label_id(ctx.label), [dep[RolldownInfo] for dep in ctx.attr.deps]),
        exports = ctx.attr.exports,
    )
    return [
        DefaultInfo(files = depset(files)),
        link_info(ctx.attr.deps, spec, files, {}),
    ]

_npm_directory = rule(
    doc = "An npm package from a directory with a `package.json`, such as a vendored repository.",
    implementation = _rolldown_npm_lib_impl,
    attrs = {
        "package_json": attr.label(allow_single_file = ["package.json"], mandatory = True),
        "srcs": attr.label_list(
            doc = "The package's files, usually `glob([\"dir/**\"])`.",
            allow_files = True,
            mandatory = True,
        ),
        "package_name": attr.string(doc = "Import name; defaults to the target name."),
        "deps": attr.label_list(
            doc = "Dependencies and peer dependencies it imports.",
            providers = [RolldownInfo],
        ),
        "exports": attr.string_dict(
            doc = "Subpath to file, for entries whose `package.json` target is not checked in.",
        ),
    },
)

def _npm_package_impl(ctx):
    package = ctx.actions.declare_directory(ctx.label.name)
    ctx.actions.run(
        executable = ctx.executable._cli,
        arguments = [
            "npm-unpack",
            "--tarball",
            ctx.file.tarball.path,
            "--integrity",
            ctx.attr.integrity,
            "--out",
            package.path,
        ],
        inputs = [ctx.file.tarball],
        outputs = [package],
        mnemonic = "NpmUnpack",
        progress_message = "Unpacking %{label}",
    )
    id = label_id(ctx.label)
    spec = npm_spec(id, ctx.attr.package_name, package.path, ctx.attr.dep_ids)
    return [
        DefaultInfo(files = depset([package])),
        NpmPackageInfo(
            id = id,
            name = ctx.attr.package_name,
            spec = json.encode(spec),
            files = depset([package]),
        ),
    ]

_npm_package = rule(
    implementation = _npm_package_impl,
    attrs = {
        "package_name": attr.string(mandatory = True),
        "tarball": attr.label(allow_single_file = True, mandatory = True),
        "integrity": attr.string(mandatory = True),
        "dep_ids": attr.string_dict(),
        "_cli": CLI,
    },
)

def _npm_package_set_impl(ctx):
    packages = [target[NpmPackageInfo] for target in ctx.attr.packages]
    root = packages[0]
    files = depset(transitive = [package.files for package in packages])
    return [
        DefaultInfo(files = root.files),
        RolldownInfo(
            id = root.id,
            name = root.name,
            surface = json.encode(npm_spec(id = root.id, name = root.name, directory = "", deps = {})),
            records = depset([
                struct(spec = package.spec, development = None, production = None)
                for package in packages
            ]),
            raw_files = files,
            type_records = depset([struct(spec = package.spec) for package in packages]),
            type_files = files,
            mode_files = {mode: files for mode in MODES},
        ),
    ]

_npm_package_set = rule(
    implementation = _npm_package_set_impl,
    attrs = {"packages": attr.label_list(providers = [NpmPackageInfo], mandatory = True)},
)

def rolldown_npm_lib(
        name,
        tarball = None,
        integrity = None,
        sha256 = None,
        size_bytes = None,
        transitive = [],
        deps = [],
        **kwargs):
    """An npm package, from a tarball or from a directory containing a `package.json`.

    `rolldown-npm` generates the tarball form. Write the directory form by hand to use a vendored
    or forked repository as it is.

    Args:
      name: Target name, and the import name unless `package_name` is set.
      tarball: Archive downloaded from a registry.
      integrity: The archive's `sha512-…` hash.
      sha256: Accepted for parity with Buck2; unused because repository rules download by
        `integrity`.
      size_bytes: Accepted for parity with Buck2; unused here.
      transitive: Labels of further packages that `deps` need. npm allows dependency cycles and
        Bazel does not, so packages list everything instead of relying on their deps' deps.
      deps: Tarball form: dict of import name to package label. Directory form: list of labels.
      **kwargs: `package_name` and common attributes. The directory form also needs
        `package_json` and `srcs`, and accepts `exports` (subpath to file) for entries whose
        `package.json` target is not checked in.
    """
    _ = (sha256, size_bytes)
    if not tarball:
        _npm_directory(name = name, deps = deps, **kwargs)
        return
    dep_labels = {import_name: _package_label(dep) for import_name, dep in dict(deps).items()}
    package_name = kwargs.pop("package_name", name)
    _npm_package(
        name = name + _PACKAGE,
        package_name = package_name,
        tarball = tarball,
        integrity = integrity,
        dep_ids = {import_name: label_id(label) for import_name, label in dep_labels.items()},
        visibility = kwargs.get("visibility"),
    )
    packages = [_package_label(":" + name)] + dep_labels.values() + [_package_label(d) for d in transitive]
    _npm_package_set(name = name, packages = {str(label): label for label in packages}.values(), **kwargs)

# Suffix of the target that holds a package's files without its dependencies.
_PACKAGE = "_package"

def _package_label(target):
    label = native.package_relative_label(target)
    return label.same_package_label(label.name + _PACKAGE)

def _npm_alias_impl(ctx):
    package = ctx.attr.package
    info = package[RolldownInfo]
    return [
        package[DefaultInfo],
        RolldownInfo(
            id = info.id,
            name = ctx.attr.import_name,
            surface = info.surface,
            records = info.records,
            raw_files = info.raw_files,
            type_records = info.type_records,
            type_files = info.type_files,
            mode_files = info.mode_files,
        ),
    ]

npm_alias = rule(
    doc = "The default version of a package, under the name that code imports.",
    implementation = _npm_alias_impl,
    attrs = {
        "import_name": attr.string(mandatory = True),
        "package": attr.label(providers = [RolldownInfo], mandatory = True),
    },
)

def npm_packages(lock, tarball):
    """Declares a target per package, named by its key.

    Args:
      lock: Decoded package list.
      tarball: Function from package key to tarball label.
    """
    packages = lock["packages"]
    for key, package in packages.items():
        rolldown_npm_lib(
            name = key,
            package_name = package["name"],
            integrity = package["integrity"],
            tarball = tarball(key),
            deps = {name: ":" + dep for name, dep in package["deps"].items()},
            transitive = [":" + dep for dep in npm_transitive(packages, key)],
            visibility = ["//visibility:public"],
        )

def _npm_lock_test_impl(ctx):
    launcher = ctx.actions.declare_file(ctx.label.name)
    command = "exec %s lock %s --out %s --check" % (
        ctx.executable._npm.short_path,
        ctx.file.lockfile.short_path,
        ctx.file.generated.short_path,
    )
    ctx.actions.write(launcher, "#!/bin/sh\n" + command + "\n", is_executable = True)
    files = [ctx.executable._npm, ctx.file.lockfile, ctx.file.generated]
    return [DefaultInfo(executable = launcher, runfiles = ctx.runfiles(files = files))]

npm_lock_test = rule(
    doc = "Fails when the generated package list no longer matches the lockfile.",
    implementation = _npm_lock_test_impl,
    attrs = {
        "lockfile": attr.label(allow_single_file = True, mandatory = True),
        "generated": attr.label(allow_single_file = [".json"], mandatory = True),
        "_npm": attr.label(default = Label("//:npm"), executable = True, cfg = "exec"),
    },
    test = True,
)
