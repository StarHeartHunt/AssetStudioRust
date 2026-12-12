use crate::archive::StreamFile;
use crate::error::{AssetStudioError, Result};
use crate::io::{EndianReader, EndianType};
use std::path::Path;

#[derive(Debug)]
pub struct WebFile {
    pub signature: String,
    pub file_list: Vec<StreamFile>,
}

impl WebFile {
    pub fn parse(reader: &mut EndianReader) -> Result<Self> {
        reader.endian = EndianType::LittleEndian;
        let signature = reader.read_string_to_null(64)?;
        if !matches!(signature.as_str(), "UnityWebData1.0" | "TuanjieWebData1.0") {
            return Err(AssetStudioError::InvalidData(
                "invalid WebFile signature".into(),
            ));
        }
        let head_length = u64::from(reader.read_u32()?);
        if !(reader.position()..=reader.len()).contains(&head_length) {
            return Err(AssetStudioError::InvalidData(
                "invalid WebFile header size".into(),
            ));
        }

        let mut file_list = Vec::new();
        while reader.position() < head_length {
            let offset = u64::from(reader.read_u32()?);
            let length = u64::from(reader.read_u32()?);
            let path_length = reader.read_u32()? as usize;
            if reader.position() + path_length as u64 > head_length || offset < head_length {
                return Err(AssetStudioError::InvalidData(
                    "invalid WebFile entry".into(),
                ));
            }
            let path = String::from_utf8_lossy(&reader.read_bytes(path_length)?).into_owned();
            let file_name = Path::new(&path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            file_list.push(StreamFile {
                path,
                file_name,
                source: reader.source().slice(offset, length)?,
            });
        }

        Ok(Self {
            signature,
            file_list,
        })
    }
}
