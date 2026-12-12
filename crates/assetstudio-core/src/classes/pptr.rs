use crate::error::Result;
use crate::serialized::{ObjectReader, SerializedFileFormatVersion};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PPtr {
    pub file_id: i32,
    pub path_id: i64,
}

impl PPtr {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let file_id = reader.read_i32()?;
        let path_id = if reader.format_version < SerializedFileFormatVersion::Unknown14 {
            reader.read_i32()? as i64
        } else {
            reader.read_i64()?
        };
        Ok(Self { file_id, path_id })
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        let file_id = v.get("m_FileID").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
        let path_id = v.get("m_PathID").and_then(|x| x.as_i64()).unwrap_or(0);
        Self { file_id, path_id }
    }

    #[inline]
    pub fn is_null(&self) -> bool {
        self.path_id == 0 || self.file_id < 0
    }
}

/// Canonical globally unique identifier of a loaded Unity object (`(file_index, path_id)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectKey {
    pub file_index: usize,
    pub path_id: i64,
}
