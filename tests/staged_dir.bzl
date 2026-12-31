"""Stages source files into a single directory artifact preserving package-relative paths."""

def _staged_dir_impl(ctx):
    files = {src.short_path: src for src in ctx.attrs.srcs}
    return [DefaultInfo(default_output = ctx.actions.symlinked_dir(ctx.label.name, files))]

staged_dir = rule(
    doc = "Exposes `srcs` as one symlinked directory preserving each file's package-relative path.",
    impl = _staged_dir_impl,
    attrs = {
        "srcs": attrs.list(attrs.source()),
    },
)
