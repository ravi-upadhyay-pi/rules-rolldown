"""Providers passed between the Bazel rules."""

RolldownInfo = provider(
    doc = "A library that can be linked.",
    fields = {
        "id": "Label string that identifies the library in specs.",
        "name": "Bare import name, or an empty string.",
        "surface": "JSON of what dependents check their imports against.",
        "records": "Postorder depset of `struct(spec, development, production)`: a library spec as JSON, and its compiled directory per mode or `None`.",
        "raw_files": "Depset of source files for the library and its dependencies.",
        "type_records": "Depset of `struct(spec)` for everything the library's types can refer to.",
        "type_files": "Depset of the files behind `type_records`.",
        "mode_files": "Dict of mode to the depset of files a link needs in that mode.",
    },
)

NpmPackageInfo = provider(
    doc = "One unpacked npm package, without its dependencies.",
    fields = {
        "id": "Label string that identifies the package in specs.",
        "name": "Import name.",
        "spec": "Library spec as JSON.",
        "files": "Depset of the package's files.",
    },
)

def label_id(label):
    """Formats a label the way it is written in the main repository."""
    return str(label).removeprefix("@@")
