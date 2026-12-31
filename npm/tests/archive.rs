//! Builds tarballs in memory.

use flate2::{Compression, write::GzEncoder};
use tar::{Builder, EntryType, Header};

/// A gzipped tarball with `files` under exactly the given names; one ending in `/` is a directory.
pub fn tarball(files: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (name, code) in files {
        let mut header = Header::new_gnu();
        // `Header::set_path` would clean up the unusual names that some tests need.
        header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(match name.ends_with('/') {
            true => EntryType::Directory,
            false => EntryType::Regular,
        });
        header.set_size(code.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append(&header, code.as_bytes()).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}
