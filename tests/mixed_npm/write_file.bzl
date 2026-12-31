"""Writes a UTF-8 text file declared as a target output."""

def _write_file_impl(ctx):
    out = ctx.actions.declare_output(ctx.attrs.out)
    ctx.actions.write(out.as_output(), "\n".join(ctx.attrs.content) + "\n")
    return [DefaultInfo(default_output = out)]

write_file = rule(
    doc = "Writes `content` lines to `out`.",
    impl = _write_file_impl,
    attrs = {
        "content": attrs.list(attrs.string()),
        "out": attrs.string(),
    },
)
