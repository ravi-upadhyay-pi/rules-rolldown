# Copyright 2026 Google LLC.
# SPDX-License-Identifier: Apache-2.0

"""Zero-dependency Bazel rule for running Python unittest suites with data/runfiles."""

def _py_unittest_impl(ctx):
    extra_args = " ".join(["'%s'" % a.replace("'", "'\"'\"'") for a in ctx.attr.extra_args])
    env_lines = []
    for k, target in ctx.attr.bin_env.items():
        exe = target[DefaultInfo].files_to_run.executable
        if exe == None:
            files = target.files.to_list()
            if not files:
                fail("py_unittest(%s): bin_env[%r] produced no files" % (ctx.label, k))
            exe = files[0]
        env_lines.append("export %s='./%s'" % (k, exe.short_path))
    launcher = ctx.actions.declare_file(ctx.label.name + ".sh")
    ctx.actions.write(
        output = launcher,
        is_executable = True,
        content = """\
#!/bin/sh
set -eu
{env_exports}
exec python3 "./{src}" {args} "$@"
""".format(
            env_exports = "\n".join(env_lines),
            src = ctx.file.src.short_path,
            args = extra_args,
        ),
    )
    all_targets = list(ctx.attr.data) + list(ctx.attr.bin_env.values())
    files = [ctx.file.src] + list(ctx.files.data)
    for t in ctx.attr.bin_env.values():
        files.extend(t.files.to_list())
    runfiles = ctx.runfiles(files = files)
    for d in all_targets:
        runfiles = runfiles.merge(d[DefaultInfo].default_runfiles)
    return [DefaultInfo(executable = launcher, runfiles = runfiles)]

py_unit_test = rule(
    implementation = _py_unittest_impl,
    test = True,
    attrs = {
        "src": attr.label(allow_single_file = [".py"], mandatory = True),
        "data": attr.label_list(allow_files = True, default = []),
        "extra_args": attr.string_list(default = []),
        "bin_env": attr.string_keyed_label_dict(default = {}),
    },
)
