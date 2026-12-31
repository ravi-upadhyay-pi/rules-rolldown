//! Turns npm registries and lockfiles into Buck2 targets, without Node or npm.

pub mod add;
pub mod digest;
pub mod lockfile;
pub mod packages;
pub mod registry;
pub mod store;
pub mod tarball;
