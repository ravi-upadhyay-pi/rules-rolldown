"""Buck2 test rule that passes when a compiled runner command exits with status 0."""

def _run_test_impl(ctx):
    cmd = cmd_args(ctx.attrs.command)
    return [
        DefaultInfo(),
        ExternalRunnerTestInfo(
            type = "blood",
            command = [cmd],
            run_from_project_root = True,
        ),
    ]

run_test = rule(
    doc = "Runs a command from the project root and passes when it exits with status 0.",
    impl = _run_test_impl,
    attrs = {
        "command": attrs.list(attrs.arg()),
    },
)
