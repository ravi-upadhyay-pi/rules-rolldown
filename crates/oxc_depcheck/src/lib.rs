// Copyright 2026 Google LLC.
// SPDX-License-Identifier: Apache-2.0

//! Metadata-only dependency, `exports` boundary, platform, and JSX checker (`OxcDepCheck`)
//! powered by real `oxc_parser`.

pub mod check;
pub mod css_extract;
pub mod js_extract;
pub mod manifest;

#[cfg(test)]
mod tests;

pub use check::{check_manifest, run_from_manifest_file, CheckSummary};
pub use manifest::{DepCheckManifest, DirectDepSpec, SourceFileEntry};
