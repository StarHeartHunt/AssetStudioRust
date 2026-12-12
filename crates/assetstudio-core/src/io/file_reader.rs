use crate::error::Result;
use crate::io::{ByteSource, EndianReader, EndianType};
use serde::{Deserialize, Serialize};
use std::path::Path;

const HEADER_BUFF_LEN: usize = 1152;
const UNITY_FS_MAGIC: &[u8; 8] = b"UnityFS\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileType {
    AssetsFile,
    BundleFile,
    WebFile,
    ResourceFile,
    GZipFile,
    BrotliFile,
    ZipFile,
}

#[derive(Debug, Clone)]
pub struct FileReader {
    pub full_path: String,
    pub file_name: String,
    pub file_type: FileType,
    pub reader: EndianReader,
}

impl FileReader {
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let p = path.as_ref();
        let full_path = p.to_string_lossy().into_owned();
        let source = ByteSource::from_file(p)?;
        Self::new(full_path, source)
    }

    pub fn new(full_path: String, source: ByteSource) -> Result<Self> {
        let file_name = Path::new(&full_path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| full_path.clone());

        let mut reader = EndianReader::new(source, EndianType::BigEndian);
        let file_type = Self::detect_file_type(&mut reader)?;

        Ok(Self {
            full_path,
            file_name,
            file_type,
            reader,
        })
    }

    fn detect_file_type(reader: &mut EndianReader) -> Result<FileType> {
        let mut header_buff = [0u8; HEADER_BUFF_LEN];
        let data_len = reader.source().read_at(0, &mut header_buff)?;
        reader.set_position(0);

        let buff = &header_buff[..data_len];
        let sig = read_cstring_prefix(buff, 20);

        match sig.as_str() {
            "UnityWeb" | "UnityRaw" | "UnityArchive" => return Ok(FileType::BundleFile),
            "UnityFS" => {
                if let Some(offset) = check_bundle_data_offset(buff, reader.source())? {
                    reader.set_position(offset as u64);
                }
                return Ok(FileType::BundleFile);
            }
            "UnityWebData1.0" | "TuanjieWebData1.0" => {
                return Ok(FileType::WebFile);
            }
            _ => {}
        }

        // 1. GZip magic
        if data_len > 2 && buff[0] == 0x1F && buff[1] == 0x8B {
            return Ok(FileType::GZipFile);
        }

        // 2. Brotli Unity WebGL marker ("brotli" at offset 0x20)
        if data_len > 38 && &buff[32..38] == b"brotli" {
            return Ok(FileType::BrotliFile);
        }

        // 3. SerializedFile
        if is_serialized_file(buff, reader.len()) {
            return Ok(FileType::AssetsFile);
        }

        // 4. Zip magic
        if data_len > 4
            && ((buff[0] == 0x50 && buff[1] == 0x4B && buff[2] == 0x03 && buff[3] == 0x04)
                || (buff[0] == 0x50 && buff[1] == 0x4B && buff[2] == 0x07 && buff[3] == 0x08))
        {
            return Ok(FileType::ZipFile);
        }

        // 5. Fake-header UnityFS bundle
        if let Some(offset) = check_bundle_data_offset(buff, reader.source())? {
            reader.set_position(offset as u64);
            return Ok(FileType::BundleFile);
        }

        Ok(FileType::ResourceFile)
    }
}

fn read_cstring_prefix(buff: &[u8], max_len: usize) -> String {
    let limit = buff.len().min(max_len);
    let end = buff[..limit].iter().position(|&b| b == 0).unwrap_or(limit);
    String::from_utf8_lossy(&buff[..end]).into_owned()
}

fn is_serialized_file(buff: &[u8], file_size: u64) -> bool {
    if file_size < 20 || buff.len() < 16 {
        return false;
    }
    let mut m_file_size = u32::from_be_bytes([buff[4], buff[5], buff[6], buff[7]]) as i64;
    let m_version = u32::from_be_bytes([buff[8], buff[9], buff[10], buff[11]]);
    let mut m_data_offset = u32::from_be_bytes([buff[12], buff[13], buff[14], buff[15]]) as i64;

    if m_version >= 22 {
        if file_size < 48 || buff.len() < 40 {
            return false;
        }
        m_file_size = i64::from_be_bytes(buff[24..32].try_into().unwrap());
        m_data_offset = i64::from_be_bytes(buff[32..40].try_into().unwrap());
    }

    m_file_size >= 0
        && m_data_offset >= 0
        && (m_file_size as u64) == file_size
        && (m_data_offset as u64) <= file_size
}

/// Prefer the first plausible header. A second signature can belong to the
/// next bundle (even for very short bundles), or to an embedded file.
fn check_bundle_data_offset(buff: &[u8], source: &ByteSource) -> Result<Option<usize>> {
    // Read the rest of a candidate header if the signature is near the end
    // of the detection window. Ignore incidental magic in resource payloads.
    const MAX_HEADER: usize = 12 + 2 * 256 + 20;
    for (offset, magic) in buff.windows(UNITY_FS_MAGIC.len()).enumerate() {
        if magic != UNITY_FS_MAGIC {
            continue;
        }
        let mut extra = [0; MAX_HEADER];
        let mut header = &buff[offset..];
        if header.len() < MAX_HEADER && (buff.len() as u64) < source.len() {
            let n = source.read_at(offset as u64, &mut extra)?;
            header = &extra[..n];
        }
        if valid_bundle_header(header, source.len() - offset as u64) {
            return Ok(Some(offset));
        }
    }
    Ok(None)
}

fn valid_bundle_header(header: &[u8], available: u64) -> bool {
    let Some(mut fields) = header.get(12..) else {
        return false;
    };
    for _ in 0..2 {
        let Some(end) = fields.iter().position(|&b| b == 0) else {
            return false;
        };
        fields = &fields[end + 1..];
    }
    if fields.len() < 20 {
        return false;
    }
    let size = u64::from_be_bytes(fields[..8].try_into().unwrap());
    let info_size = u32::from_be_bytes(fields[8..12].try_into().unwrap());
    let header_size = header.len() - fields.len() + 20;
    size <= available && size >= header_size as u64 + u64::from(info_size)
}
