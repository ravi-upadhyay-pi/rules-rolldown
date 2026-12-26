"""Module extension that downloads npm tarballs, for lockfiles and `rolldown-npm` stores."""

load("//starlark:npm.bzl", "npm_repo_name")

def _npm_tarball_impl(rctx):
    url = rctx.attr.url
    if url.startswith("file:"):
        rctx.symlink(rctx.path(rctx.attr.lock).dirname.get_child(*url[5:].split("/")), "package.tgz")
    else:
        rctx.download(url, "package.tgz", integrity = rctx.attr.integrity)
    rctx.file("BUILD.bazel", "exports_files([\"package.tgz\"], visibility = [\"//visibility:public\"])\n")

_npm_tarball = repository_rule(
    implementation = _npm_tarball_impl,
    attrs = {
        "url": attr.string(mandatory = True),
        "integrity": attr.string(mandatory = True),
        "lock": attr.label(mandatory = True),
    },
)

def _npm_hub_impl(rctx):
    """Declares targets that refer to one repository per tarball, so unused ones never download."""
    lock = json.decode(rctx.read(rctx.attr.lock))
    rctx.file("lock.bzl", "LOCK = %s\n" % repr(lock))
    if rctx.attr.tarballs_only:
        rctx.file("BUILD.bazel", "".join([
            "alias(\n    name = %r,\n    actual = %r,\n    visibility = [%r],\n)\n" %
            (key, _tarball(rctx.attr.hub, key), "//visibility:public")
            for key in lock["packages"]
        ]))
        return
    rctx.file("BUILD.bazel", """load("{rules}", "npm_packages")
load("//:lock.bzl", "LOCK")

npm_packages(LOCK, {tarballs}.get)
""".format(
        rules = Label("//bazel:npm.bzl"),
        tarballs = repr({key: _tarball(rctx.attr.hub, key) for key in lock["packages"]}),
    ))
    for name, key in lock["direct"].items():
        rctx.file(name + "/BUILD.bazel", """load("{rules}", "npm_alias")

npm_alias(
    name = "{target}",
    import_name = "{name}",
    package = "//:{key}",
    visibility = ["//visibility:public"],
)
""".format(rules = Label("//bazel:npm.bzl"), target = name.split("/")[-1], name = name, key = key))

def _tarball(hub, key):
    return "@%s//:package.tgz" % npm_repo_name(hub, key)

_npm_hub = repository_rule(
    implementation = _npm_hub_impl,
    attrs = {
        "hub": attr.string(mandatory = True),
        "lock": attr.label(mandatory = True),
        "tarballs_only": attr.bool(),
    },
)

def _npm_impl(mctx):
    for module in mctx.modules:
        for tag in module.tags.from_lockfile:
            _declare(mctx, tag.name, tag.lock, tarballs_only = False)
        for tag in module.tags.from_tarballs:
            _declare(mctx, tag.name, tag.file, tarballs_only = True)

def _declare(mctx, hub, lock, tarballs_only):
    for key, package in json.decode(mctx.read(lock))["packages"].items():
        _npm_tarball(
            name = npm_repo_name(hub, key),
            url = package["url"],
            integrity = package["integrity"],
            lock = lock,
        )
    _npm_hub(name = hub, hub = hub, lock = lock, tarballs_only = tarballs_only)

npm = module_extension(
    implementation = _npm_impl,
    tag_classes = {
        "from_lockfile": tag_class(
            doc = "Declares `@<name>//<package>` for each direct dependency in a lockfile.",
            attrs = {
                "name": attr.string(default = "npm"),
                "lock": attr.label(
                    doc = "Written by `rolldown-npm lock` from pnpm-lock.yaml or package-lock.json.",
                    mandatory = True,
                ),
            },
        ),
        "from_tarballs": tag_class(
            doc = "Makes the tarballs of a `rolldown-npm` store available to its targets.",
            attrs = {
                "name": attr.string(default = "npm_tarballs"),
                "file": attr.label(doc = "The store's `tarballs.json`.", mandatory = True),
            },
        ),
    },
)
