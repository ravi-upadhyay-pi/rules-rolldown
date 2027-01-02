//! Turns a bundle's manifest into Rolldown's options.

use crate::link::{Added, Host};
use crate::manifest::{Bundle, Format, Mode, Platform};
use crate::output::{ChunkGroup, ChunkLimits, CodeSplitting, MinifyOptions, Sourcemap};
use rolldown::{
    AddonOutputOption, BundlerOptions, BundlerTransformOptions, CodeSplittingMode, Either,
    ExperimentalOptions, InnerOptions, InputItem, LegalComments, ManualCodeSplittingOptions,
    MatchGroup, MatchGroupName, MatchGroupTest, OutputFormat, PreserveEntrySignatures,
    PropertyReadSideEffects, RawCompressOptions, RawMangleOptions, RawMinifyOptions,
    RawMinifyOptionsDetailed, ResolveOptions, SourceMapPathTransform, SourceMapType,
    TreeshakeOptions, TsConfig,
};
use std::path::Path;
use std::sync::Arc;

pub fn bundler_options(
    root: &Path,
    bundle: &Bundle,
    input: Vec<InputItem>,
    host: &Arc<Host>,
) -> BundlerOptions {
    let (format, extension) = match bundle.format {
        Format::Esm => (OutputFormat::Esm, "mjs"),
        Format::Cjs => (OutputFormat::Cjs, "cjs"),
        Format::Iife => (OutputFormat::Iife, "js"),
    };
    let node_env = format!("\"{}\"", bundle.mode.node_env());
    let define = [("process.env.NODE_ENV".to_string(), node_env)];
    let filename = |template: &Option<String>, default: &str| {
        template.clone().unwrap_or_else(|| format!("{default}.{extension}"))
    };
    // Groups are named by the user, so their chunks show the name.
    let chunk = if bundle.code_splitting.is_some() { "[name]-[hash]" } else { "chunk-[hash]" };
    let minify = bundle.minify.options();
    let transform_host = Arc::clone(host);
    BundlerOptions {
        input: Some(input),
        cwd: Some(root.to_path_buf()),
        platform: Some(match bundle.platform {
            Platform::Browser => rolldown::Platform::Browser,
            Platform::Node => rolldown::Platform::Node,
            Platform::Neutral => rolldown::Platform::Neutral,
        }),
        format: Some(format),
        entry_filenames: Some(filename(&bundle.filenames.entry, "[name]").into()),
        chunk_filenames: Some(filename(&bundle.filenames.chunk, chunk).into()),
        asset_filenames: bundle.filenames.asset.clone().map(Into::into),
        code_splitting: Some(code_splitting(bundle, host)),
        preserve_entry_signatures: preserve_entry_signatures(bundle),
        strict_execution_order: Some(bundle.strict_execution_order),
        define: Some(define.into_iter().chain(bundle.define.clone()).collect()),
        treeshake: minify.as_ref().map_or_else(Default::default, treeshake),
        drop_labels: minify.as_ref().map(|options| options.drop_labels.clone()),
        legal_comments: minify
            .as_ref()
            .filter(|options| !options.legal_comments)
            .map(|_| LegalComments::None),
        minify: Some(match minify {
            Some(options) => minify_options(&options, bundle.format),
            // Rolldown leaves code that only constants make unreachable to the minifier.
            None if bundle.mode == Mode::Production => RawMinifyOptions::DeadCodeEliminationOnly,
            None => RawMinifyOptions::Bool(false),
        }),
        keep_names: Some(bundle.keep_names),
        sourcemap: bundle.sourcemap.map(|sourcemap| match sourcemap {
            Sourcemap::File => SourceMapType::File,
            Sourcemap::Hidden => SourceMapType::Hidden,
            Sourcemap::Inline => SourceMapType::Inline,
        }),
        sourcemap_path_transform: Some(SourceMapPathTransform::new(Arc::new(
            move |source, map| {
                let source = transform_host.source_name(source, map);
                Box::pin(async { Ok(source) })
            },
        ))),
        post_banner: Some(chunk_text(host, |added| added.banner)),
        post_footer: Some(chunk_text(host, |added| added.footer)),
        experimental: Some(ExperimentalOptions {
            resolve_new_url_to_asset: Some(bundle.url_assets),
            lazy_barrel: Some(bundle.lazy_barrel),
            ..Default::default()
        }),
        tsconfig: Some(TsConfig::Auto(false)),
        transform: Some(BundlerTransformOptions {
            // Compiling already lowered all JSX except what a library asked to preserve.
            jsx: Some(Either::Left("preserve".into())),
            target: (!bundle.target.is_empty()).then(|| Either::Left(bundle.target.clone())),
            ..Default::default()
        }),
        // Imports the host does not know must not fall back to a stray `node_modules`.
        resolve: Some(ResolveOptions { modules: Some(vec![]), ..Default::default() }),
        ..Default::default()
    }
}

/// The banner or footer that plugins gave a chunk, added after it is minified.
fn chunk_text(host: &Arc<Host>, select: fn(Added) -> Option<String>) -> AddonOutputOption {
    let host = Arc::clone(host);
    AddonOutputOption::Fn(Arc::new(move |chunk| {
        let text = select(host.added_to_chunk(&chunk.filename));
        Box::pin(async { Ok(text) })
    }))
}

fn preserve_entry_signatures(bundle: &Bundle) -> Option<PreserveEntrySignatures> {
    if bundle.drop_entry_exports {
        return Some(PreserveEntrySignatures::False);
    }
    let moves_entries = bundle.code_splitting.as_ref().is_some_and(|splitting| {
        let mut limits =
            splitting.groups.iter().map(|group| group.limits).chain([splitting.limits]);
        limits.any(|limits| limits.include_dependencies_recursively == Some(false))
    });
    // Such groups can need exports of an entry that its own module does not have.
    moves_entries.then_some(PreserveEntrySignatures::AllowExtension)
}

fn minify_options(options: &MinifyOptions, format: Format) -> RawMinifyOptions {
    // Node finds the exports of CommonJS by reading the code, which needs these names.
    let reserved: &[&str] = if format == Format::Cjs { &["exports", "module"] } else { &[] };
    let reserved = reserved.iter().map(|name| (*name).into()).collect();
    RawMinifyOptions::Object(RawMinifyOptionsDetailed {
        mangle: options
            .mangle
            .then(|| RawMangleOptions { reserved: Some(reserved), ..Default::default() }),
        compress: options.compress.then(|| RawCompressOptions {
            drop_console: Some(options.drop_console),
            ..Default::default()
        }),
        remove_whitespace: options.whitespace,
    })
}

fn treeshake(options: &MinifyOptions) -> TreeshakeOptions {
    let functions = &options.pure_functions;
    TreeshakeOptions::Option(InnerOptions {
        manual_pure_functions: (!functions.is_empty()).then(|| functions.iter().cloned().collect()),
        property_read_side_effects: options
            .pure_property_reads
            .then_some(PropertyReadSideEffects::False),
        unknown_global_side_effects: options.pure_globals.then_some(false),
        ..Default::default()
    })
}

fn code_splitting(bundle: &Bundle, host: &Arc<Host>) -> CodeSplittingMode {
    let Some(CodeSplitting { groups, limits }) = &bundle.code_splitting else {
        return CodeSplittingMode::Bool(!bundle.single_file && bundle.format != Format::Iife);
    };
    CodeSplittingMode::Advanced(ManualCodeSplittingOptions {
        min_size: limits.min_size.map(f64::from),
        max_size: limits.max_size.map(f64::from),
        min_module_size: limits.min_module_size.map(f64::from),
        max_module_size: limits.max_module_size.map(f64::from),
        min_share_count: limits.min_share_count,
        include_dependencies_recursively: limits.include_dependencies_recursively,
        groups: Some(groups.iter().map(|group| match_group(group, host)).collect()),
    })
}

fn match_group(group: &ChunkGroup, host: &Arc<Host>) -> MatchGroup {
    let ChunkLimits {
        min_size,
        max_size,
        min_module_size,
        max_module_size,
        min_share_count,
        include_dependencies_recursively,
    } = group.limits;
    let (host, matched) = (Arc::clone(host), group.clone());
    MatchGroup {
        name: MatchGroupName::Static(group.name.clone()),
        test: Some(MatchGroupTest::Function(Arc::new(move |id| {
            let is_match = host.is_in_group(id, &matched);
            Box::pin(async move { Ok(Some(is_match)) })
        }))),
        priority: group.priority,
        min_size: min_size.map(f64::from),
        max_size: max_size.map(f64::from),
        min_module_size: min_module_size.map(f64::from),
        max_module_size: max_module_size.map(f64::from),
        min_share_count,
        entries_aware: group.entries_aware,
        entries_aware_merge_threshold: group.entries_aware_merge_threshold.map(f64::from),
        include_dependencies_recursively,
        ..Default::default()
    }
}
