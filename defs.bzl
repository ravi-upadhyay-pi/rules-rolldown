load(
    "//rolldown:macros.bzl",
    _oxc_plugin = "oxc_plugin",
    _rolldown_bundle = "rolldown_bundle",
    _rolldown_lib = "rolldown_lib",
    _rolldown_npm_lib = "rolldown_npm_lib",
)

rolldown_lib = _rolldown_lib
rolldown_npm_lib = _rolldown_npm_lib
rolldown_bundle = _rolldown_bundle
oxc_plugin = _oxc_plugin
