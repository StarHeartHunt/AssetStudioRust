pub mod byte_source;
pub mod compression;
pub mod endian_reader;
pub mod file_reader;
pub mod resource_reader;

pub use byte_source::ByteSource;
pub use compression::{
    CompressionType, DEFAULT_MAX_DECOMPRESSED_BYTES, decompress_block, decompress_brotli,
    decompress_brotli_limited, decompress_gzip, decompress_gzip_limited, decompress_lzma_web,
    decompress_lzma_web_limited,
};
pub use endian_reader::{EndianReader, EndianType};
pub use file_reader::{FileReader, FileType};
pub use resource_reader::{ResourceData, ResourceLocation, ResourceRegistry};
