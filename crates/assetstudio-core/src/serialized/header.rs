use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum SerializedFileFormatVersion {
    Unsupported = 1,
    Unknown2 = 2,
    Unknown3 = 3,
    Unknown5 = 5,
    Unknown6 = 6,
    Unknown7 = 7,
    Unknown8 = 8,
    Unknown9 = 9,
    Unknown10 = 10,
    HasScriptTypeIndex = 11,
    Unknown12 = 12,
    HasTypeTreeHashes = 13,
    Unknown14 = 14,
    SupportsStrippedObject = 15,
    RefactoredClassId = 16,
    RefactorTypeData = 17,
    RefactorShareableTypeTreeData = 18,
    TypeTreeNodeWithTypeFlags = 19,
    SupportsRefObject = 20,
    StoresTypeDependencies = 21,
    LargeFilesSupport = 22,
    ExtractedTypeTreeSupport = 23,
    IndependentTypeTreeVersion = 24,
    SerializeReferenceRegistryFirst = 25,
    SharedSubTreeSupport = 26,
    NotTested = 27,
}

impl SerializedFileFormatVersion {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Unsupported,
            2 => Self::Unknown2,
            3 => Self::Unknown3,
            5 => Self::Unknown5,
            6 => Self::Unknown6,
            7 => Self::Unknown7,
            8 => Self::Unknown8,
            9 => Self::Unknown9,
            10 => Self::Unknown10,
            11 => Self::HasScriptTypeIndex,
            12 => Self::Unknown12,
            13 => Self::HasTypeTreeHashes,
            14 => Self::Unknown14,
            15 => Self::SupportsStrippedObject,
            16 => Self::RefactoredClassId,
            17 => Self::RefactorTypeData,
            18 => Self::RefactorShareableTypeTreeData,
            19 => Self::TypeTreeNodeWithTypeFlags,
            20 => Self::SupportsRefObject,
            21 => Self::StoresTypeDependencies,
            22 => Self::LargeFilesSupport,
            23 => Self::ExtractedTypeTreeSupport,
            24 => Self::IndependentTypeTreeVersion,
            25 => Self::SerializeReferenceRegistryFirst,
            26 => Self::SharedSubTreeSupport,
            _ if v >= 27 => Self::NotTested,
            _ => Self::Unsupported,
        }
    }

    pub fn raw(self) -> u32 {
        self as u32
    }
}

#[derive(Debug, Clone)]
pub struct SerializedFileHeader {
    pub metadata_size: u32,
    pub file_size: i64,
    pub version: SerializedFileFormatVersion,
    pub raw_version: u32,
    pub data_offset: i64,
    pub endianess: u8,
    pub reserved: [u8; 3],
}
