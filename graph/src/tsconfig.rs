//! Compiler options written by the build rules, using their attribute names.

use serde::Deserialize;

/// Options that change compiled JavaScript. The runner and the type checker both apply them.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct EmitOptions {
    pub jsx: Jsx,
    pub jsx_import_source: Option<String>,
    pub jsx_factory: Option<String>,
    pub jsx_fragment_factory: Option<String>,
    pub experimental_decorators: bool,
    pub emit_decorator_metadata: bool,
    pub use_define_for_class_fields: Option<bool>,
    pub verbatim_module_syntax: bool,
    /// Mostly affects checking, but also the decorator metadata of nullable types.
    pub strict: Option<bool>,
    /// ECMAScript edition such as `es2020`; `None` keeps modern syntax.
    pub target: Option<String>,
}

impl EmitOptions {
    pub fn is_strict(&self) -> bool {
        self.strict.unwrap_or(true)
    }

    /// Whether class fields are defined rather than assigned, which TypeScript derives from
    /// `target` by default.
    pub fn defines_class_fields(&self) -> bool {
        if let Some(explicit) = self.use_define_for_class_fields {
            return explicit;
        }
        let Some(target) = self.target.as_deref() else {
            return true;
        };
        let target = target.to_ascii_lowercase();
        if target == "esnext" {
            return true;
        }
        target
            .strip_prefix("es")
            .and_then(|version| version.parse::<u32>().ok())
            .is_some_and(|year| year >= 2022)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Jsx {
    /// Imports the JSX runtime, using its development version in development mode.
    #[default]
    ReactJsx,
    /// Always imports the development version of the JSX runtime.
    ReactJsxdev,
    /// Calls `jsx_factory`, or `React.createElement`.
    React,
    /// Leaves JSX as written.
    Preserve,
}

/// Options that only decide which type errors are reported.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CheckOptions {
    /// Standard libraries such as `esnext` and `dom`.
    pub lib: Vec<String>,
    pub isolated_declarations: bool,
    pub no_unchecked_indexed_access: bool,
    pub exact_optional_property_types: bool,
    pub no_unchecked_side_effect_imports: Option<bool>,
    pub erasable_syntax_only: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defines_class_fields_unset_follows_target() {
        // Arrange: no target, legacy shorthand/older editions, and editions with class fields.
        let targets = [
            None,
            Some("es3"),
            Some("es5"),
            Some("es6"),
            Some("ES6"),
            Some("es2015"),
            Some("es2021"),
            Some("es2022"),
            Some("ES2022"),
            Some("es2024"),
            Some("esnext"),
            Some("ESNext"),
        ];

        // Act: ask for each target.
        let defines = targets.map(|target| {
            let target = target.map(str::to_string);
            EmitOptions { target, ..Default::default() }.defines_class_fields()
        });

        // Assert: only es2022+ and esnext (or unset) define fields instead of assigning them.
        assert_eq!(
            defines,
            [true, false, false, false, false, false, false, true, true, true, true, true]
        );
    }
}
