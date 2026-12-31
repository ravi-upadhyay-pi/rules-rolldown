"""The Buck2 `tsconfig` rule."""

load("//buck2:providers.bzl", "TsConfigInfo", "label_id")
load("//starlark:core.bzl", "CHECK_OPTIONS", "EMIT_OPTIONS", "merge_tsconfig")

def _tsconfig_impl(ctx):
    parent = ctx.attrs.extends
    options = merge_tsconfig(
        label_id(ctx.label),
        parent[TsConfigInfo].options if parent else {},
        {name: getattr(ctx.attrs, name) for name in EMIT_OPTIONS + CHECK_OPTIONS},
    )
    return [DefaultInfo(), TsConfigInfo(options = options)]

_STRING = attrs.option(attrs.string(), default = None)
_BOOL = attrs.option(attrs.bool(), default = None)

_tsconfig = rule(
    impl = _tsconfig_impl,
    attrs = {
        "extends": attrs.option(attrs.dep(providers = [TsConfigInfo]), default = None),
        "jsx": _STRING,
        "jsx_import_source": _STRING,
        "jsx_factory": _STRING,
        "jsx_fragment_factory": _STRING,
        "experimental_decorators": _BOOL,
        "emit_decorator_metadata": _BOOL,
        "use_define_for_class_fields": _BOOL,
        "verbatim_module_syntax": _BOOL,
        "isolated_declarations": _BOOL,
        "strict": _BOOL,
        "no_unchecked_indexed_access": _BOOL,
        "exact_optional_property_types": _BOOL,
        "no_unchecked_side_effect_imports": _BOOL,
        "erasable_syntax_only": _BOOL,
        "lib": attrs.option(attrs.list(attrs.string()), default = None),
        "target": _STRING,
    },
)

def tsconfig(name, visibility = ["PUBLIC"], **kwargs):
    """Declares compiler options for `rolldown_lib`, `rolldown_test`, and `rolldown_toolchain`.

    Compiling and type checking read the same options. The build decides how modules are found and
    where output goes, so there are no options for that.

    Args:
      name: Target name.
      visibility: Targets that may use these options.
      **kwargs: `extends` (a `tsconfig` whose options apply unless set here), `jsx` (`react-jsx` by
        default, `react-jsxdev`, `react`, or `preserve`), `jsx_import_source`, `jsx_factory`,
        `jsx_fragment_factory`, `experimental_decorators`, `emit_decorator_metadata`,
        `use_define_for_class_fields`, `verbatim_module_syntax`, `isolated_declarations`, `strict`
        (on by default), `no_unchecked_indexed_access`, `exact_optional_property_types`,
        `no_unchecked_side_effect_imports` (on by default), `erasable_syntax_only`, `lib` (follows
        `platforms` by default), `target` (such as `es2020`), and common attributes.
    """
    _tsconfig(name = name, visibility = visibility, **kwargs)
