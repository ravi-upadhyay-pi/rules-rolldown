"""The Bazel `rolldown_bundle` and `rolldown_dev` rules."""

load("@bazel_skylib//rules:common_settings.bzl", "BuildSettingInfo")
load("//bazel:cli.bzl", "CLI")
load("//bazel:library.bzl", "PLUGIN_ATTRS", "bound_plugins", "plugin_kwargs")
load("//bazel:providers.bzl", "RolldownInfo", "label_id")
load("//starlark:core.bzl", "bundle_spec")

FORCE_RAW = attr.label(default = Label("//bazel:force_raw"), providers = [BuildSettingInfo])

def link_inputs(info, mode, raw):
    """Library specs and input files for a link, using compiled libraries unless `raw`."""
    libraries = []
    for record in info.records.to_list():
        library = json.decode(record.spec)
        compiled = None if raw else getattr(record, mode)
        if compiled:
            library["compiled"] = compiled.path
        libraries.append(library)
    return struct(libraries = libraries, files = info.raw_files if raw else info.mode_files[mode])

def merge_infos(targets):
    """A provider-shaped struct covering several root libraries."""
    infos = [target[RolldownInfo] for target in targets]
    return struct(
        records = depset(transitive = [info.records for info in infos], order = "postorder"),
        raw_files = depset(transitive = [info.raw_files for info in infos]),
        mode_files = {
            mode: depset(transitive = [info.mode_files[mode] for info in infos])
            for mode in infos[0].mode_files
        } if infos else {},
    )

def run_bundle(ctx, spec, files):
    """Links `spec` into the directory `<name>.dist`."""
    spec_file = ctx.actions.declare_file(ctx.label.name + ".bundle.json")
    ctx.actions.write(spec_file, json.encode(spec))
    out = ctx.actions.declare_directory(ctx.label.name + ".dist")
    ctx.actions.run(
        executable = ctx.executable.cli,
        arguments = ["bundle", "--spec", spec_file.path, "--out", out.path],
        inputs = depset([spec_file], transitive = [files]),
        outputs = [out],
        mnemonic = "RolldownBundle",
        progress_message = "Bundling %{label}",
    )
    return out

def static_file_map(ctx):
    """Output path to `File` for the `static_files` attribute."""
    files = {}
    for path, target in ctx.attr.static_files.items():
        outputs = target.files.to_list()
        if len(outputs) != 1:
            fail("%s: `static_files[%r]` needs one file or directory, but %s has %d" % (
                ctx.label,
                path,
                target.label,
                len(outputs),
            ))
        files[path] = outputs[0]
    return files

def _spec(ctx, raw):
    link = link_inputs(merge_infos(ctx.attr.entries.values()), ctx.attr.mode, raw)
    static_files = static_file_map(ctx)
    spec = bundle_spec(
        label = label_id(ctx.label),
        entries = {
            name: struct(library = target[RolldownInfo].id, path = None)
            for name, target in ctx.attr.entries.items()
        },
        libraries = link.libraries,
        platform = ctx.attr.platform,
        mode = ctx.attr.mode,
        format = ctx.attr.format,
        target = ctx.attr.target,
        define = ctx.attr.define,
        plugins = bound_plugins(ctx),
        minify = ctx.attr.minify,
        sourcemap = ctx.attr.sourcemap,
        single_file = ctx.attr.single_file,
        strict_execution_order = ctx.attr.strict_execution_order,
        static_files = {path: file.path for path, file in static_files.items()},
    )
    own_files = static_files.values() + ctx.files.plugin_inputs
    return spec, depset(own_files, transitive = [link.files])

def _rolldown_bundle_impl(ctx):
    raw = ctx.attr.force_raw or ctx.attr._force_raw[BuildSettingInfo].value
    spec, files = _spec(ctx, raw)
    return [DefaultInfo(files = depset([run_bundle(ctx, spec, files)]))]

def _rolldown_dev_impl(ctx):
    spec, files = _spec(ctx, raw = True)
    spec_file = ctx.actions.declare_file(ctx.label.name + ".dev.json")
    ctx.actions.write(spec_file, json.encode(spec))
    launcher = ctx.actions.declare_file(ctx.label.name)
    command = "exec %s dev --spec %s --port %d \"$@\"" % (
        ctx.executable.cli.short_path,
        spec_file.short_path,
        ctx.attr.port,
    )
    ctx.actions.write(launcher, "#!/bin/sh\n" + command + "\n", is_executable = True)

    # Specs name files by their build path, so the same layout is recreated for the server.
    runfiles = ctx.runfiles(
        files = [ctx.executable.cli, spec_file],
        symlinks = {file.path: file for file in files.to_list()},
    )
    return [DefaultInfo(executable = launcher, runfiles = runfiles)]

_ATTRS = PLUGIN_ATTRS | {
    "entries": attr.string_keyed_label_dict(providers = [RolldownInfo], mandatory = True),
    "platform": attr.string(default = "browser"),
    "format": attr.string(default = "esm"),
    "target": attr.string(),
    "define": attr.string_dict(),
    "minify": attr.bool(),
    "sourcemap": attr.bool(),
    "single_file": attr.bool(),
    "strict_execution_order": attr.bool(),
    "static_files": attr.string_keyed_label_dict(allow_files = True),
    "cli": CLI,
}

_rolldown_bundle = rule(
    implementation = _rolldown_bundle_impl,
    attrs = _ATTRS | {
        "mode": attr.string(default = "production"),
        "force_raw": attr.bool(),
        "_force_raw": FORCE_RAW,
    },
)

_rolldown_dev = rule(
    implementation = _rolldown_dev_impl,
    attrs = _ATTRS | {
        "mode": attr.string(default = "development"),
        "port": attr.int(default = 4173),
    },
    executable = True,
)

def rolldown_bundle(name, entry = None, entries = {}, plugins = [], **kwargs):
    """Links libraries into the directory `<name>.dist`.

    Args:
      name: Target name, and the output name of `entry`.
      entry: `rolldown_lib` whose `.` export starts the bundle.
      entries: Output name to `rolldown_lib`, for several entries.
      plugins: `plugin(...)` uses that shape the output.
      **kwargs: `platform` (`browser` or `node`), `mode` (`production` or `development`), `format`
        (`esm`, `cjs`, `iife`), `target` (such as `es2020`), `define`, `minify`, `sourcemap`,
        `single_file`, `strict_execution_order`, `static_files` (output path to file
        or directory), `force_raw`
        (ignore precompiled libraries), `cli`, and common attributes.
    """
    _rolldown_bundle(
        name = name,
        entries = _entries(name, entry, entries),
        **(plugin_kwargs(plugins) | kwargs)
    )

def rolldown_dev(name, entry = None, entries = {}, plugins = [], **kwargs):
    """Serves a bundle from sources and reloads the page when they change.

    Args:
      name: Target name, for `bazel run`.
      entry: `rolldown_lib` whose `.` export starts the bundle.
      entries: Output name to `rolldown_lib`, for several entries.
      plugins: `plugin(...)` uses that shape the output.
      **kwargs: `port`, and the attributes of `rolldown_bundle` except `force_raw`.
    """
    _rolldown_dev(
        name = name,
        entries = _entries(name, entry, entries),
        **(plugin_kwargs(plugins) | kwargs)
    )

def _entries(name, entry, entries):
    if (entry == None) == (not entries):
        fail("%s: set exactly one of `entry` and `entries`" % name)
    return entries or {name: entry}
