"""Buck2 test rules running Cargo format, Clippy, and Rust tests."""

def _cargo_test_impl(ctx):
    args = cmd_args(
        "sh",
        "-eu",
        "-c",
        ctx.attrs.script,
        "sh",
        ctx.attrs.manifest,
    )
    if ctx.attrs.tsrs != None:
        tsrs_dir = ctx.attrs.tsrs[DefaultInfo].default_outputs[0]
        args.add(cmd_args(tsrs_dir, format = "{}/tsrs"))
    return [
        DefaultInfo(),
        ExternalRunnerTestInfo(
            type = "cargo",
            command = [args],
            run_from_project_root = True,
        ),
    ]

cargo_check_test = rule(
    impl = _cargo_test_impl,
    attrs = {
        "manifest": attrs.source(),
        "script": attrs.string(),
        "tsrs": attrs.option(attrs.exec_dep(), default = None),
    },
)
