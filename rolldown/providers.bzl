# Providers shared across rules-rolldown Buck2 targets.

OxcPluginInfo = provider(
    doc = "Metadata and compiled rlib for a Rust crate implementing RolldownPlugin.",
    fields = {
        "name": provider_field(str),
        "crate_name": provider_field(str),
        "plugin_struct": provider_field(str),
        "rlib": provider_field(Artifact),
        "deps": provider_field(list[str], default = []),
    },
)

RolldownLibInfo = provider(
    doc = """Propagates either a transparent raw-source lib (prebundle = False)
    or a cached prebundled .mjs package boundary (prebundle = True).""",
    fields = {
        "name": provider_field(str),
        "package_name": provider_field(str),
        "prebundled": provider_field(bool),
        # Artifact emitted only when prebundle = True.
        "mjs": provider_field(Artifact | None, default = None),
        "manifest": provider_field(Artifact | None, default = None),
        # Direct raw sources (only populated for prebundle = False).
        "raw_srcs": provider_field(list[Artifact], default = []),
        # Transitive raw sources from all prebundle = False deps.
        "transitive_raw_srcs": provider_field(list[Artifact], default = []),
        # Transitive prebundled package entries: list of structs(package_name, mjs).
        "transitive_prebundled": provider_field(list[typing.Any], default = []),
        # Package names that must stay external when prebundling downstream libs.
        "externals": provider_field(list[str], default = []),
        # Transitive OxcPluginInfo entries collected from deps + self.
        "plugins": provider_field(list[OxcPluginInfo], default = []),
    },
)

RolldownBundleInfo = provider(
    doc = "Final linked web application bundle output.",
    fields = {
        "name": provider_field(str),
        "entry": provider_field(str),
        "mjs": provider_field(Artifact),
        "html": provider_field(Artifact),
        "manifest": provider_field(Artifact),
        "linked_packages": provider_field(list[str], default = []),
    },
)

NpmSourceInfo = provider(
    doc = "Materialized source artifact for a public npm package.",
    fields = {
        "package": provider_field(str),
        "version": provider_field(str),
        "source": provider_field(Artifact),
        "manifest": provider_field(Artifact),
    },
)
