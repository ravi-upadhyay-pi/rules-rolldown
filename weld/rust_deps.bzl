"""Third-party Rust crates used by this repository, each at one version."""

_VERSIONS = {
    "anyhow": "1.0.105",
    "arcstr": "1.2.0",
    "base64": "0.23.1",
    "clap": "4.6.10",
    "fast-glob": "1.1.2",
    "flate2": "1.1.11",
    "lightningcss": "1.0.0-alpha.72",
    "nodejs-built-in-modules": "1.0.0",
    "nodejs-semver": "8.0.1",
    "oxc_allocator": "0.144.0",
    "oxc_ast": "0.144.0",
    "oxc_ast_visit": "0.144.0",
    "oxc_codegen": "0.144.0",
    "oxc_diagnostics": "0.144.0",
    "oxc_parser": "0.144.0",
    "oxc_resolver": "11.24.2",
    "oxc_semantic": "0.144.0",
    "oxc_span": "0.144.0",
    "oxc_transformer": "0.144.0",
    "oxc_transformer_plugins": "0.144.0",
    "rayon": "1.12.0",
    "rolldown": "1.2.4",
    "rolldown_common": "1.2.4",
    "rolldown_dev": "1.2.4",
    "rolldown_error": "1.2.4",
    "rolldown_plugin": "1.2.4",
    "rolldown_sourcemap": "1.2.4",
    "rquickjs": "0.15.0",
    "serde": "1.0.230",
    "serde_json": "1.0.157",
    "serde_yaml_ng": "0.10.0",
    "sha2": "0.11.3",
    "string_wizard": "1.2.4",
    "tar": "0.4.47",
    "tempfile": "3.27.0",
    "tokio": "1.55.0",
    "tsrs_compiler": "7.1.0",
    "tsrs_core": "7.1.0",
    "tsrs_module": "7.1.0",
    "tsrs_tsoptions": "7.1.0",
    "tsrs_vfs": "7.1.0",
}

# Crate name to label. The repo is explicit because `rolldown_runner` also runs in other repositories.
RUST_DEPS = {
    name: "@third_party//rust/{0}/{1}:{0}".format(name, version)
    for name, version in _VERSIONS.items()
}

def rust_deps(*names):
    """Labels of the crates called `names`."""
    return [RUST_DEPS[name] for name in names]
