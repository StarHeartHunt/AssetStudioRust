use crate::typetree::TypeTree;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default)]
pub struct SerializedType {
    pub class_id: i32,
    pub is_stripped_type: bool,
    pub script_type_index: i16,
    pub type_tree: Option<TypeTree>,
    pub script_id: Option<[u8; 16]>,
    pub old_type_hash: Option<[u8; 16]>,
    pub type_dependencies: Vec<i32>,
    pub klass_name: Option<String>,
    pub name_space: Option<String>,
    pub asm_name: Option<String>,
    pub extracted_hash: Option<String>,
    pub sub_tree_hashes: Vec<String>,
}

impl SerializedType {
    /// Computes XXH3-64 over `old_type_hash` matching AssetStudioMod's `SerializedType.Match`.
    pub fn match_hashes(&self, targets: &[u64]) -> bool {
        let Some(hash_bytes) = self.old_type_hash else {
            return false;
        };
        let h = xxhash_rust::xxh3::xxh3_64(&hash_bytes);
        targets.contains(&h)
    }
}

#[derive(Debug, Clone)]
pub struct ObjectInfo {
    pub byte_start: i64,
    pub byte_size: u32,
    pub type_id: i32,
    pub class_id: i32,
    pub is_destroyed: u16,
    pub stripped: u8,
    pub path_id: i64,
    pub serialized_type_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalSerializedObjectIdentifier {
    pub local_serialized_file_index: i32,
    pub local_identifier_in_file: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileIdentifier {
    pub guid: [u8; 16],
    pub file_type: i32,
    pub path_name: String,
    pub file_name: String,
}
