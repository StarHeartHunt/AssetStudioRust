pub mod bundle_file;
pub mod web_file;

use crate::io::ByteSource;

#[derive(Debug, Clone)]
pub struct StreamFile {
    pub path: String,
    pub file_name: String,
    pub source: ByteSource,
}

pub use bundle_file::{ArchiveFlags, BundleFile, BundleHeader, StorageBlock, StorageBlockFlags};
pub use web_file::WebFile;
