"""The Weld `rolldown_plugin` rule, the built-in plugins, and how other rules attach them."""

load("@third_party//rust_rules:defs.bzl", "RustInfo", "RustLinkInfo", "rust_library")
load("//starlark:core.bzl", "MODES", "plugin_error", "plugin_use", "plugins_error")
load("//starlark:output.bzl", "html_error", "html_options", "html_page")
load("//rules:providers.bzl", "NpmPackageInfo", "RolldownInfo", "RolldownPluginInfo", "TsConfigInfo", "label_id", "unique_artifact_map")
load("//rules:runner.bzl", "plugin_deps")
load("//rules:toolchain.bzl", "RolldownToolchainInfo")

# Attributes of rules that attach plugins.
PLUGIN_ATTRS = {
    "plugins": attrs.list(attrs.dep(providers = [RolldownPluginInfo]), default = []),
    "runner": attrs.option(attrs.exec_dep(providers = [RunInfo]), default = None),
}

def plugin_infos(ctx, scopes = None):
    """The attached plugins, or only those whose scope is in `scopes`."""
    infos = [plugin[RolldownPluginInfo] for plugin in ctx.attrs.plugins]
    return [info for info in infos if scopes == None or info.scope in scopes]

def plugin_uses(ctx, phase, plugins, may_match_nothing = []):
    """What the runner needs to run `plugins` in `phase`, after checking that they fit together.

    Plugins with a scope in `may_match_nothing` may attach to a library without files for them.
    """
    error = plugins_error(phase, plugins)
    if error:
        fail("%s: %s" % (label_id(ctx.label), error))
    node = cmd_args(ctx.attrs._toolchain[RolldownToolchainInfo].node)
    return [plugin_use(plugin, node, plugin.scope in may_match_nothing) for plugin in plugins]

def has_custom_plugins(plugins):
    """Whether any of `plugins` is missing from the stock runner."""
    return any([not plugin.builtin for plugin in plugins])

def select_runner(ctx, needs_custom):
    """The target's own `runner`, or else the toolchain's stock one unless custom plugins run."""
    if ctx.attrs.runner:
        return ctx.attrs.runner[RunInfo]
    toolchain = ctx.attrs._toolchain[RolldownToolchainInfo]
    return toolchain.runner if needs_custom else toolchain.stock_runner

def _tool(dep):
    """A tool's command, or its file if it is not runnable."""
    return cmd_args(dep[RunInfo]) if RunInfo in dep else dep[DefaultInfo].default_outputs[0]

def _rolldown_plugin_impl(ctx):
    rust_lib = ctx.attrs.rust_lib
    _, error = unique_artifact_map(
        label_id(ctx.label),
        "typings",
        [(typing.short_path, typing) for typing in ctx.attrs.typings],
    )
    if error:
        fail(error)
    info = RolldownPluginInfo(
        plugin_name = ctx.attrs.plugin_name or ctx.label.name,
        builtin = ctx.attrs.builtin,
        rust_lib = rust_lib.label if rust_lib else None,
        crate_name = rust_lib[RustInfo].crate_name if rust_lib else None,
        scope = ctx.attrs.scope,
        modes = ctx.attrs.modes,
        tsconfig = ctx.attrs.tsconfig[TsConfigInfo] if ctx.attrs.tsconfig else None,
        typings = ctx.attrs.typings,
        virtual_modules = ctx.attrs.virtual_modules,
        runtime_deps = [
            struct(label = dep.label, rolldown = dep[RolldownInfo], npm_package = dep[NpmPackageInfo])
            for dep in ctx.attrs.runtime_deps
        ],
        tools = {name: _tool(dep) for name, dep in ctx.attrs.tools.items()},
        default_inputs = ctx.attrs.default_inputs,
        options = json.decode(ctx.attrs.options),
    )
    error = plugin_error(info)
    if error:
        fail("%s: %s" % (label_id(ctx.label), error))
    # Forwarding the library's Rust providers lets `rust_binary` link this target directly.
    if rust_lib:
        return [
            rust_lib[DefaultInfo],
            rust_lib[RustInfo],
            rust_lib[RustLinkInfo],
            info,
        ]
    return [DefaultInfo(), info]

_rolldown_plugin = rule(
    impl = _rolldown_plugin_impl,
    attrs = {
        "builtin": attrs.bool(default = False),
        "default_inputs": attrs.dict(attrs.string(), attrs.source(), default = {}),
        "modes": attrs.list(attrs.string(), default = MODES),
        "options": attrs.string(default = "{}"),
        "plugin_name": attrs.string(default = ""),
        # Only packages, because a library would need the runner that the plugin is part of.
        "runtime_deps": attrs.list(attrs.dep(providers = [NpmPackageInfo, RolldownInfo]), default = []),
        "rust_lib": attrs.option(
            attrs.dep(providers = [RustInfo, RustLinkInfo]),
            default = None,
        ),
        "scope": attrs.string(),
        "tools": attrs.dict(attrs.string(), attrs.exec_dep(), default = {}),
        "tsconfig": attrs.option(attrs.dep(providers = [TsConfigInfo]), default = None),
        "typings": attrs.list(attrs.source(), default = []),
        "virtual_modules": attrs.list(attrs.string(), default = []),
    },
)

def rolldown_plugin(
        name,
        srcs = [],
        deps = [],
        crate = None,
        impl = None,
        plugin_name = None,
        scope = "lib",
        modes = MODES,
        tsconfig = None,
        typings = [],
        virtual_modules = [],
        runtime_deps = [],
        tools = {},
        default_inputs = {},
        options = {},
        visibility = ["PUBLIC"]):
    """Declares a plugin written in Rust, for `plugins` of the other rules.

    Args:
      name: Target name.
      srcs: Rust files of the plugin. The only file, or else `lib.rs`, defines
        `pub fn register(registry: &mut Registry) -> Result<()>`.
      deps: Rust libraries that `srcs` use besides the plugin SDK, `anyhow`, `serde`, and
        `serde_json`.
      crate: Crate name of `srcs`; `<name>_lib` by default.
      impl: `rust_library` to use instead of `srcs`, such as one shared by several plugins.
      plugin_name: Name that `register` gives the plugin; the target name by default.
      scope: `lib` to change a library's own files, `bundle` to shape the output, or `both`.
      modes: Modes in which the plugin runs.
      tsconfig: `tsconfig` of libraries that attach the plugin and do not set their own.
      typings: `.d.ts` files for type checking the targets that attach the plugin, and no others.
      virtual_modules: Modules that only this plugin may provide. A final `*` claims every name
        that starts with what is before it.
      runtime_deps: npm packages that the plugin's output imports, added to the `deps` of targets
        that attach it.
      tools: Name to program that the plugin runs, found with `HostContext::tool`.
      default_inputs: Option name to file. The plugin receives the file's path as that option.
      options: Remaining options, passed to the plugin.
      visibility: Targets that may use the plugin.
    """
    if bool(srcs) == bool(impl):
        fail("rolldown_plugin(%r): set exactly one of `srcs` and `impl`" % name)
    if impl and (deps or crate):
        fail("rolldown_plugin(%r): `deps` and `crate` describe `srcs`; set them on `impl` itself" % name)
    if srcs:
        impl = ":%s_lib" % name
        rust_library(
            name = impl[1:],
            srcs = srcs,
            crate = crate,
            crate_root = srcs[0] if len(srcs) == 1 and ":" not in srcs[0] else None,
            edition = "2024",
            deps = plugin_deps(deps, repo_name(), package_name()),
        )
    _rolldown_plugin(
        name = name,
        default_inputs = default_inputs,
        modes = modes,
        options = json.encode(options),
        plugin_name = plugin_name or name,
        runtime_deps = runtime_deps,
        rust_lib = impl,
        scope = scope,
        tools = tools,
        tsconfig = tsconfig,
        typings = typings,
        virtual_modules = virtual_modules,
        visibility = visibility,
    )

def _builtin_plugin(name, plugin_name, options, visibility, default_inputs = {}):
    """A bundle plugin that every runner contains."""
    _rolldown_plugin(
        name = name,
        builtin = True,
        default_inputs = default_inputs,
        options = json.encode(options),
        plugin_name = plugin_name,
        scope = "bundle",
        visibility = visibility,
    )

def html_plugin(
        name,
        title = None,
        public_path = "/",
        entries = None,
        template = None,
        pages = None,
        visibility = ["PUBLIC"]):
    """Declares a plugin that writes pages loading the bundle.

    Args:
      name: Target name.
      title: Title of `index.html`; `App` by default.
      public_path: URL of the directory that the bundle is served from, or `./` for URLs relative to
        each page. Local servers use the same path, or `/` if it is on another host.
      entries: Output names of the entries that `index.html` loads; all by default.
      template: Page to add tags to instead of an empty one; it must contain `</head>`.
      pages: Output path to `html_page(...)`, instead of only `index.html` as described by `title`,
        `entries`, and `template`.
      visibility: Targets that may use the plugin.
    """
    if pages == None:
        pages = {"index.html": html_page(title = title or "App", entries = entries, template = template)}
    elif title or entries or template:
        fail("html_plugin(%r): with `pages`, set `title`, `entries`, and `template` on each page" % name)
    error = html_error(pages)
    if error:
        fail("html_plugin(%r): %s" % (name, error))
    _builtin_plugin(
        name = name,
        default_inputs = {path: page.template for path, page in pages.items() if page.template},
        options = html_options(public_path, pages),
        plugin_name = "html",
        visibility = visibility,
    )

def banner_plugin(name, text, visibility = ["PUBLIC"]):
    """Declares a plugin that starts every JavaScript file with `text`, such as a license notice."""
    _builtin_plugin(name, "banner", {"text": text}, visibility)
