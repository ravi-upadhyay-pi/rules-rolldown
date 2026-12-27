"""Providers passed between the Buck2 rules."""

# Holds `struct(spec, compiled)` per library: its spec with artifacts as paths, and its compiled
# directory per mode.
LibrarySet = transitive_set()

RolldownInfo = provider(
    doc = "A library that can be linked.",
    fields = {
        "id": provider_field(str),
        "name": provider_field(str),
        "surface": provider_field(dict),
        "libraries": provider_field(LibrarySet),
        # `libraries` plus the packages that only provide types.
        "typed_libraries": provider_field(LibrarySet),
    },
)

NpmPackageInfo = provider(
    doc = "One unpacked npm package, without its dependencies.",
    fields = {
        "id": provider_field(str),
        "name": provider_field(str),
        "library": provider_field(LibrarySet),
    },
)

def label_id(label):
    """Formats a label without its configuration."""
    return str(label.raw_target())

def owned_path(ctx, artifact):
    """An artifact's logical path."""
    return ctx.label.package + "/" + artifact.short_path if ctx.label.package else artifact.short_path
