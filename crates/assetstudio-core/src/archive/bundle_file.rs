use crate::archive::StreamFile;
use crate::error::{AssetStudioError, Result};
use crate::io::{
    ByteSource, CompressionType, EndianReader, EndianType, decompress_block,
    decompress_lzma_web_limited,
};
use crate::logger::Logger;
use crate::options::AssetsManagerOptions;
use crate::unity_version::UnityVersion;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
use std::path::Path;

pub mod archive_flags {
    pub const COMPRESSION_TYPE_MASK: u32 = 0x003F;
    pub const BLOCKS_AND_DIRECTORY_INFO_COMBINED: u32 = 0x0040;
    pub const BLOCKS_INFO_AT_THE_END: u32 = 0x0080;
    pub const OLD_WEB_PLUGIN_COMPATIBILITY: u32 = 0x0100;
    pub const BLOCK_INFO_NEED_PADDING_AT_START: u32 = 0x0200;

    // UnityCN encryption flags
    pub const CN_V1: u32 = 0x0200;
    pub const CN_V2_V3: u32 = 0x1400;
}

pub mod storage_block_flags {
    pub const COMPRESSION_TYPE_MASK: u16 = 0x003F;
    pub const STREAMED: u16 = 0x0040;
}

pub type ArchiveFlags = u32;
pub type StorageBlockFlags = u16;

#[derive(Debug, Clone)]
pub struct BundleHeader {
    pub signature: String,
    pub version: u32,
    pub unity_version: String,
    pub unity_revision: UnityVersion,
    pub size: i64,
    pub compressed_blocks_info_size: u32,
    pub uncompressed_blocks_info_size: u32,
    pub flags: ArchiveFlags,
}

#[derive(Debug, Clone)]
pub struct StorageBlock {
    pub uncompressed_size: u32,
    pub compressed_size: u32,
    pub flags: StorageBlockFlags,
    pub offset: u64,
}

#[derive(Debug, Clone)]
pub struct BundleNode {
    pub offset: i64,
    pub size: i64,
    pub flags: u32,
    pub path: String,
}

#[derive(Debug)]
pub struct BundleFile {
    pub header: BundleHeader,
    pub blocks_info: Vec<StorageBlock>,
    pub directory_info: Vec<BundleNode>,
    pub file_list: Vec<StreamFile>,
    pub is_data_after_bundle: bool,
    pub end_position: u64,
}

impl BundleFile {
    pub fn parse(
        reader: &mut EndianReader,
        options: &AssetsManagerOptions,
        logger: &dyn Logger,
        is_multi_bundle: bool,
    ) -> Result<Self> {
        let mut budget = options.max_decompressed_bytes;
        Self::parse_with_budget(reader, options, logger, is_multi_bundle, &mut budget)
    }

    pub fn parse_with_budget(
        reader: &mut EndianReader,
        options: &AssetsManagerOptions,
        logger: &dyn Logger,
        _is_multi_bundle: bool,
        remaining_budget: &mut u64,
    ) -> Result<Self> {
        // Alignment and offsets in a prefixed or concatenated archive are
        // relative to the signature, not the beginning of the outer file.
        let start = reader.position();
        let mut local =
            EndianReader::new(reader.source().slice_from(start)?, EndianType::BigEndian);
        let mut bundle = Self::parse_at_start(&mut local, options, logger, remaining_budget)?;
        bundle.end_position += start;
        reader.set_position(bundle.end_position);
        Ok(bundle)
    }

    fn parse_at_start(
        reader: &mut EndianReader,
        options: &AssetsManagerOptions,
        logger: &dyn Logger,
        remaining_budget: &mut u64,
    ) -> Result<Self> {
        let signature = reader.read_string_to_null(64)?;
        let version = reader.read_u32()?;
        let unity_version = reader.read_string_to_null(256)?;
        let unity_rev_str = reader.read_string_to_null(256)?;
        let unity_revision =
            UnityVersion::try_parse(&unity_rev_str).unwrap_or_else(UnityVersion::stripped);

        let mut header = BundleHeader {
            signature: signature.clone(),
            version,
            unity_version,
            unity_revision,
            size: 0,
            compressed_blocks_info_size: 0,
            uncompressed_blocks_info_size: 0,
            flags: 0,
        };

        let mut blocks_info = Vec::new();
        let mut directory_info = Vec::new();
        let mut file_list = Vec::new();
        let mut is_data_after_bundle = false;

        match signature.as_str() {
            "UnityArchive" => {
                logger.warn("UnityArchive format is not implemented.");
            }
            "UnityWeb" | "UnityRaw" if version != 6 => {
                Self::parse_legacy(
                    reader,
                    &mut header,
                    &mut blocks_info,
                    &mut directory_info,
                    &mut file_list,
                    options,
                    remaining_budget,
                )?;
            }
            "UnityFS" | "UnityWeb" | "UnityRaw" => {
                Self::parse_unityfs(
                    reader,
                    &mut header,
                    &mut blocks_info,
                    &mut directory_info,
                    &mut file_list,
                    &mut is_data_after_bundle,
                    options,
                    logger,
                    remaining_budget,
                )?;
            }
            other => {
                return Err(AssetStudioError::Unsupported(format!(
                    "unsupported bundle signature: {other}"
                )));
            }
        }

        let end_position = reader.position();
        Ok(Self {
            header,
            blocks_info,
            directory_info,
            file_list,
            is_data_after_bundle,
            end_position,
        })
    }

    fn parse_legacy(
        reader: &mut EndianReader,
        header: &mut BundleHeader,
        blocks_info: &mut Vec<StorageBlock>,
        directory_info: &mut Vec<BundleNode>,
        file_list: &mut Vec<StreamFile>,
        _options: &AssetsManagerOptions,
        remaining_budget: &mut u64,
    ) -> Result<()> {
        if header.version >= 4 {
            let _hash = reader.read_bytes(16)?;
            let _crc = reader.read_u32()?;
        }
        let _minimum_streamed_bytes = reader.read_u32()?;
        header.size = reader.read_u32()? as i64;
        let _num_levels_before_streaming = reader.read_u32()?;
        let level_count = reader.read_i32()?;
        if level_count <= 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "invalid legacy bundle level_count {level_count}"
            )));
        }
        let mut last_block = StorageBlock {
            uncompressed_size: 0,
            compressed_size: 0,
            flags: 0,
            offset: 0,
        };
        for _ in 0..level_count {
            let compressed_size = reader.read_u32()?;
            let uncompressed_size = reader.read_u32()?;
            last_block = StorageBlock {
                uncompressed_size,
                compressed_size,
                flags: 0,
                offset: 0,
            };
        }
        blocks_info.push(last_block.clone());

        if header.version >= 2 {
            let _complete_file_size = reader.read_u32()?;
        }
        if header.version >= 3 {
            let _file_info_header_size = reader.read_u32()?;
        }

        reader.set_position(header.size as u64);
        let raw = reader.read_bytes(last_block.compressed_size as usize)?;
        let data = if header.signature == "UnityWeb" {
            let out = decompress_lzma_web_limited(&raw, *remaining_budget)?;
            *remaining_budget = remaining_budget.saturating_sub(out.len() as u64);
            out
        } else {
            raw
        };

        let blocks_source = ByteSource::from_vec(data);
        let mut dir_reader = EndianReader::new(blocks_source.clone(), EndianType::BigEndian);
        let nodes_count = dir_reader.read_i32()?;
        if nodes_count < 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "invalid legacy bundle nodes_count {nodes_count}"
            )));
        }
        for _ in 0..nodes_count {
            let path = dir_reader.read_string_to_null(1024)?;
            let offset = dir_reader.read_u32()? as i64;
            let size = dir_reader.read_u32()? as i64;
            directory_info.push(BundleNode {
                offset,
                size,
                flags: 0,
                path,
            });
        }

        for node in directory_info.iter() {
            let sub = blocks_source.slice(node.offset as u64, node.size as u64)?;
            let file_name = Path::new(&node.path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| node.path.clone());
            file_list.push(StreamFile {
                path: node.path.clone(),
                file_name,
                source: sub,
            });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_unityfs(
        reader: &mut EndianReader,
        header: &mut BundleHeader,
        blocks_info: &mut Vec<StorageBlock>,
        directory_info: &mut Vec<BundleNode>,
        file_list: &mut Vec<StreamFile>,
        is_data_after_bundle: &mut bool,
        options: &AssetsManagerOptions,
        logger: &dyn Logger,
        remaining_budget: &mut u64,
    ) -> Result<()> {
        header.size = reader.read_i64()?;
        header.compressed_blocks_info_size = reader.read_u32()?;
        header.uncompressed_blocks_info_size = reader.read_u32()?;
        header.flags = reader.read_u32()?;
        if header.signature != "UnityFS" {
            let _ = reader.read_u8()?;
        }

        if header.size < reader.position() as i64 || header.size as u64 > reader.len() {
            return Err(AssetStudioError::InvalidData(format!(
                "invalid bundle size {} for stream of {} bytes",
                header.size,
                reader.len()
            )));
        }
        let end = header.size as u64;
        *is_data_after_bundle = end < reader.len();

        let mut unity_ver = header.unity_revision.clone();
        if let Some(custom) = &options.game_specific.custom_unity_version {
            if !unity_ver.is_stripped() && &unity_ver != custom {
                logger.warn(format!(
                    "Overriding bundle Unity version {} with custom version {}",
                    unity_ver, custom
                ));
            }
            unity_ver = custom.clone();
        }

        // UnityCN encryption check (matching AssetStudioMod)
        Self::unity_cn_check(reader, header, &unity_ver, options)?;

        // Read BlocksInfo and Directory
        Self::read_blocks_info_and_directory(
            reader,
            header,
            &unity_ver,
            options,
            blocks_info,
            directory_info,
            remaining_budget,
        )?;

        if (header.flags & archive_flags::BLOCK_INFO_NEED_PADDING_AT_START) != 0 {
            reader.align(16);
        }

        let data_end = if header.flags & archive_flags::BLOCKS_INFO_AT_THE_END != 0 {
            end - u64::from(header.compressed_blocks_info_size)
        } else {
            end
        };
        let mut data =
            EndianReader::new(reader.source().slice(0, data_end)?, EndianType::BigEndian);
        data.set_position(reader.position());
        reader.set_position(end);

        // Keep node slices inside the current bundle, including on the zero-copy path.
        let total_uncompressed: u64 = blocks_info.iter().map(|b| b.uncompressed_size as u64).sum();
        #[cfg(not(target_arch = "wasm32"))]
        let use_disk = options.decompress_to_disk || total_uncompressed >= (i32::MAX as u64);

        let uncompressed = blocks_info.iter().all(|b| {
            (b.flags & storage_block_flags::COMPRESSION_TYPE_MASK) == 0
                && b.compressed_size == b.uncompressed_size
        });
        let blocks_source = if uncompressed {
            data.source().slice(data.position(), total_uncompressed)?
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            if use_disk {
                if total_uncompressed > *remaining_budget {
                    return Err(AssetStudioError::Decompression {
                        algorithm: "UnityFS",
                        message: format!(
                            "bundle uncompressed size {total_uncompressed} exceeds remaining decompression budget {}",
                            *remaining_budget
                        ),
                    });
                }
                *remaining_budget -= total_uncompressed;
                Self::decompress_blocks_to_disk(&mut data, header, blocks_info, options)?
            } else {
                if total_uncompressed > *remaining_budget {
                    return Err(AssetStudioError::Decompression {
                        algorithm: "UnityFS",
                        message: format!(
                            "bundle uncompressed size {total_uncompressed} exceeds remaining decompression budget {}",
                            *remaining_budget
                        ),
                    });
                }
                *remaining_budget -= total_uncompressed;
                Self::decompress_blocks_to_memory(
                    &mut data,
                    header,
                    blocks_info,
                    options,
                    total_uncompressed as usize,
                )?
            }
            #[cfg(target_arch = "wasm32")]
            {
                if total_uncompressed > *remaining_budget {
                    return Err(AssetStudioError::Decompression {
                        algorithm: "UnityFS",
                        message: format!(
                            "bundle uncompressed size {total_uncompressed} exceeds remaining decompression budget {}",
                            *remaining_budget
                        ),
                    });
                }
                *remaining_budget -= total_uncompressed;
                Self::decompress_blocks_to_memory(
                    &mut data,
                    header,
                    blocks_info,
                    options,
                    usize::try_from(total_uncompressed).map_err(|_| {
                        AssetStudioError::InvalidData(
                            "bundle uncompressed size exceeds WebAssembly address space".into(),
                        )
                    })?,
                )?
            }
        };

        for node in directory_info.iter() {
            let sub = blocks_source.slice(node.offset as u64, node.size as u64)?;
            let file_name = Path::new(&node.path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| node.path.clone());
            file_list.push(StreamFile {
                path: node.path.clone(),
                file_name,
                source: sub,
            });
        }

        Ok(())
    }

    fn unity_cn_check(
        reader: &mut EndianReader,
        header: &BundleHeader,
        unity_ver: &UnityVersion,
        options: &AssetsManagerOptions,
    ) -> Result<()> {
        if (header.flags & archive_flags::BLOCKS_INFO_AT_THE_END) != 0 || unity_ver.is_stripped() {
            return Ok(());
        }

        let has_cn_flag = if unity_ver.lt_major(2020)
            || unity_ver.in_range_1_3(2020, (2020, 3, 34))
            || unity_ver.in_range_1_3(2021, (2021, 3, 2))
            || unity_ver.in_range_1_3(2022, (2022, 1, 1))
        {
            (header.flags & archive_flags::CN_V1) != 0
        } else {
            (header.flags & archive_flags::CN_V2_V3) != 0
        };

        if !has_cn_flag {
            return Ok(());
        }

        let saved_pos = reader.position();
        if saved_pos + 70 <= reader.len() {
            reader.set_position(saved_pos + 70);
            let mut probe_blocks = Vec::new();
            let mut probe_dirs = Vec::new();
            let mut probe_budget = options.max_decompressed_bytes;
            let probe_res = Self::read_blocks_info_and_directory(
                reader,
                header,
                unity_ver,
                options,
                &mut probe_blocks,
                &mut probe_dirs,
                &mut probe_budget,
            );
            reader.set_position(saved_pos);
            if probe_res.is_ok() {
                return Err(AssetStudioError::Unsupported(
                    "Unsupported bundle file. UnityCN encryption was detected.".into(),
                ));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn read_blocks_info_and_directory(
        reader: &mut EndianReader,
        header: &BundleHeader,
        unity_ver: &UnityVersion,
        options: &AssetsManagerOptions,
        blocks_info: &mut Vec<StorageBlock>,
        directory_info: &mut Vec<BundleNode>,
        remaining_budget: &mut u64,
    ) -> Result<()> {
        let at_end = header.flags & archive_flags::BLOCKS_INFO_AT_THE_END != 0;
        let optional_padding = header.version == 6 && unity_ver.ge_tuple2(2019, 4);
        if header.version >= 7 {
            reader.align(16);
        } else if optional_padding && !at_end && has_v6_padding(reader, header)? {
            reader.align(16);
        }

        let comp_size = header.compressed_blocks_info_size as usize;
        let uncomp_size = header.uncompressed_blocks_info_size as usize;
        if comp_size as u64 > (header.size as u64).saturating_sub(reader.position()) {
            return Err(AssetStudioError::InvalidData(format!(
                "compressed blocks info size {comp_size} exceeds stream length {}",
                reader.len()
            )));
        }

        let blocks_info_compressed = if at_end {
            let saved = reader.position();
            let target = (header.size as u64)
                .checked_sub(comp_size as u64)
                .ok_or_else(|| {
                    AssetStudioError::InvalidData("invalid BlocksInfoAtTheEnd offset".into())
                })?;
            reader.set_position(target);
            let bytes = reader.read_bytes(comp_size)?;
            reader.set_position(saved);
            bytes
        } else {
            reader.read_bytes(comp_size)?
        };

        let comp_type = compression_type(
            header.flags & archive_flags::COMPRESSION_TYPE_MASK,
            options.game_specific.bundles.custom_block_info_compression,
        )?;

        if (uncomp_size as u64) > *remaining_budget {
            return Err(AssetStudioError::Decompression {
                algorithm: "BlocksInfo",
                message: format!(
                    "blocks info uncompressed size {uncomp_size} exceeds remaining decompression budget {}",
                    *remaining_budget
                ),
            });
        }
        *remaining_budget -= uncomp_size as u64;

        let blocks_info_bytes = decompress_block(comp_type, &blocks_info_compressed, uncomp_size)?;
        if blocks_info_bytes.len() != uncomp_size {
            return Err(AssetStudioError::Decompression {
                algorithm: "BlocksInfo",
                message: format!(
                    "expected {uncomp_size} bytes, got {}",
                    blocks_info_bytes.len()
                ),
            });
        }

        let mut br = EndianReader::from_bytes(blocks_info_bytes, EndianType::BigEndian);
        let _uncompressed_data_hash = br.read_bytes(16)?;
        let blocks_count = br.read_checked_count(if header.version >= 9 { 18 } else { 10 })?;
        blocks_info.reserve(blocks_count);
        for _ in 0..blocks_count {
            let uncompressed_size = br.read_u32()?;
            let compressed_size = br.read_u32()?;
            let flags = br.read_u16()?;
            let offset = if header.version >= 9 {
                br.read_u64()?
            } else {
                0
            };
            blocks_info.push(StorageBlock {
                uncompressed_size,
                compressed_size,
                flags,
                offset,
            });
        }

        if optional_padding && at_end {
            // At the end the directory is independent of alignment. Infer the
            // start of the blocks from their sizes, even for all-zero data.
            let compressed: u64 = blocks_info
                .iter()
                .map(|b| u64::from(b.compressed_size))
                .sum();
            let aligned = reader.position().next_multiple_of(16);
            if aligned + compressed + comp_size as u64 == header.size as u64 {
                reader.set_position(aligned);
            }
        }

        let nodes_count = br.read_checked_count(21)?;
        directory_info.reserve(nodes_count);
        for _ in 0..nodes_count {
            let offset = br.read_i64()?;
            let size = br.read_i64()?;
            let flags = br.read_u32()?;
            let path = br.read_string_to_null(1024)?;
            directory_info.push(BundleNode {
                offset,
                size,
                flags,
                path,
            });
        }

        Ok(())
    }

    fn read_and_decompress_single_block(
        reader: &mut EndianReader,
        header: &BundleHeader,
        block: &StorageBlock,
        options: &AssetsManagerOptions,
    ) -> Result<Vec<u8>> {
        let comp_type = compression_type(
            u32::from(block.flags & storage_block_flags::COMPRESSION_TYPE_MASK),
            options.game_specific.bundles.custom_block_compression,
        )?;

        let compressed = reader.read_bytes(block.compressed_size as usize)?;
        if header.version >= 9
            && matches!(
                comp_type,
                CompressionType::Lz4
                    | CompressionType::Lz4HC
                    | CompressionType::Zstd
                    | CompressionType::Oodle
            )
        {
            reader.align(16);
        }

        let out = decompress_block(comp_type, &compressed, block.uncompressed_size as usize)?;
        if out.len() != block.uncompressed_size as usize {
            return Err(AssetStudioError::Decompression {
                algorithm: "Block",
                message: format!(
                    "decompressed block size {} != expected {}",
                    out.len(),
                    block.uncompressed_size
                ),
            });
        }
        Ok(out)
    }

    fn decompress_blocks_to_memory(
        reader: &mut EndianReader,
        header: &BundleHeader,
        blocks_info: &[StorageBlock],
        options: &AssetsManagerOptions,
        total_uncompressed: usize,
    ) -> Result<ByteSource> {
        let mut buf = Vec::with_capacity(total_uncompressed);
        for block in blocks_info {
            let chunk = Self::read_and_decompress_single_block(reader, header, block, options)?;
            buf.extend_from_slice(&chunk);
        }
        Ok(ByteSource::from_vec(buf))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn decompress_blocks_to_disk(
        reader: &mut EndianReader,
        header: &BundleHeader,
        blocks_info: &[StorageBlock],
        options: &AssetsManagerOptions,
    ) -> Result<ByteSource> {
        let mut tmp = if let Some(cache_dir) = &options.custom_cache_path {
            std::fs::create_dir_all(cache_dir)?;
            tempfile::NamedTempFile::new_in(cache_dir)?
        } else {
            tempfile::NamedTempFile::new()?
        };

        let mut total_written = 0u64;
        for block in blocks_info {
            let chunk = Self::read_and_decompress_single_block(reader, header, block, options)?;
            tmp.write_all(&chunk)?;
            total_written += chunk.len() as u64;
        }
        tmp.flush()?;
        let temp_path = tmp.into_temp_path();
        let reopened = std::fs::File::open(&temp_path)?;
        Ok(ByteSource::from_temp_file(
            reopened,
            temp_path,
            0,
            total_written,
        ))
    }
}

fn compression_type(flags: u32, custom: CompressionType) -> Result<CompressionType> {
    // Game-specific tags may be outside Unity's enum. A zero tag always
    // denotes an uncompressed block, even in a mixed-compression bundle.
    if flags != 0 && custom != CompressionType::Auto {
        Ok(custom)
    } else {
        CompressionType::from_u32(flags)
    }
}

// Some 2019.4 writers align v6 headers. With an uncompressed directory its
// 16-byte hash may also start with zeroes, so first check whether the
// unaligned block count fits the table (24 fixed bytes and 10 per block).
fn has_v6_padding(reader: &EndianReader, header: &BundleHeader) -> Result<bool> {
    let pos = reader.position();
    let aligned = pos.next_multiple_of(16);
    let size = u64::from(header.compressed_blocks_info_size);
    if pos == aligned || size == 0 || aligned + size > header.size as u64 {
        return Ok(false);
    }
    let mut probe = reader.clone();
    if probe
        .read_bytes((aligned - pos) as usize)?
        .iter()
        .any(|&b| b != 0)
    {
        return Ok(false);
    }
    if header.flags & archive_flags::COMPRESSION_TYPE_MASK != 0 {
        return Ok(true);
    }
    if size < 24 {
        return Ok(false);
    }
    probe.set_position(pos + 16);
    let count = u64::from(probe.read_u32()?);
    Ok((count == 0 && size > 24) || 24 + count * 10 > size)
}
