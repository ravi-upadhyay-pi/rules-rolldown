//! How a bundle's output is written, as chosen by the build rules.

use serde::Deserialize;

/// Whether to minify, or how.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Minify {
    Enabled(bool),
    Options(MinifyOptions),
}

impl Default for Minify {
    fn default() -> Minify {
        Minify::Enabled(false)
    }
}

impl Minify {
    pub fn is_enabled(&self) -> bool {
        !matches!(self, Minify::Enabled(false))
    }

    /// The options to minify with; `None` when it is off.
    pub fn options(&self) -> Option<MinifyOptions> {
        match self {
            Minify::Enabled(is_enabled) => is_enabled.then(MinifyOptions::default),
            Minify::Options(options) => Some(options.clone()),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MinifyOptions {
    /// Shortens names that are not visible outside the bundle.
    pub mangle: bool,
    /// Rewrites code to shorter forms.
    pub compress: bool,
    pub whitespace: bool,
    /// Keeps comments such as `/*! … */` and `@license`.
    pub legal_comments: bool,
    pub drop_console: bool,
    /// Labels whose statements are removed.
    pub drop_labels: Vec<String>,
    /// Functions whose calls are removed when nothing uses the result.
    pub pure_functions: Vec<String>,
    /// Whether to remove unused property reads, although a getter could run.
    pub pure_property_reads: bool,
    /// Whether to remove unused mentions of globals, although one could be missing.
    pub pure_globals: bool,
}

impl Default for MinifyOptions {
    fn default() -> MinifyOptions {
        MinifyOptions {
            mangle: true,
            compress: true,
            whitespace: true,
            legal_comments: true,
            drop_console: false,
            drop_labels: Vec::new(),
            pure_functions: Vec::new(),
            pure_property_reads: false,
            pure_globals: false,
        }
    }
}

/// Rules for which modules share a chunk. Sizes are in bytes.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CodeSplitting {
    pub groups: Vec<ChunkGroup>,
    /// Limits of groups that do not set their own.
    #[serde(flatten)]
    pub limits: ChunkLimits,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChunkGroup {
    pub name: String,
    /// Globs of npm package names.
    pub packages: Vec<String>,
    /// Globs of the logical paths of library files.
    pub files: Vec<String>,
    /// The group with the highest number gets a module that several match.
    pub priority: Option<u32>,
    /// Whether modules needed by different entries go into different chunks.
    pub entries_aware: Option<bool>,
    /// Size below which chunks made by `entries_aware` are merged.
    pub entries_aware_merge_threshold: Option<u32>,
    #[serde(flatten)]
    pub limits: ChunkLimits,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChunkLimits {
    pub min_size: Option<u32>,
    pub max_size: Option<u32>,
    pub min_module_size: Option<u32>,
    pub max_module_size: Option<u32>,
    /// Number of entries that need a module before it is grouped.
    pub min_share_count: Option<u32>,
    /// Whether what a module imports joins its group.
    pub include_dependencies_recursively: Option<bool>,
}

/// Templates of output paths, with placeholders such as `[name]` and `[hash]`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filenames {
    pub entry: Option<String>,
    pub chunk: Option<String>,
    pub asset: Option<String>,
    /// Stylesheets of entries.
    pub stylesheet: Option<String>,
    /// Stylesheets that entries share, or that dynamic imports load.
    pub stylesheet_chunk: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Sourcemap {
    /// A `.map` file that the code links to.
    File,
    /// A `.map` file without a link to it.
    Hidden,
    /// Inside the code.
    Inline,
}
