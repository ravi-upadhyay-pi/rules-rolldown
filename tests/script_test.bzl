"""Runs a Python script as a test with the system interpreter."""

def _script_test_impl(ctx):
    launcher = ctx.actions.declare_file(ctx.label.name)
    args = " ".join([ctx.file.src.short_path] + [file.short_path for file in ctx.files.data])
    ctx.actions.write(launcher, "#!/bin/sh\nexec python3 %s\n" % args, is_executable = True)
    runfiles = ctx.runfiles(files = [ctx.file.src] + ctx.files.data)
    return [DefaultInfo(executable = launcher, runfiles = runfiles)]

script_test = rule(
    implementation = _script_test_impl,
    attrs = {
        "src": attr.label(allow_single_file = [".py"], mandatory = True),
        "data": attr.label_list(allow_files = True),
    },
    test = True,
)
