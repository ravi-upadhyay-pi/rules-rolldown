//! Turns npm registries and lockfiles into Bazel and Buck2 targets, without Node or npm.

pub mod add;
pub mod digest;
pub mod lockfile;
pub mod packages;
pub mod registry;
pub mod store;
