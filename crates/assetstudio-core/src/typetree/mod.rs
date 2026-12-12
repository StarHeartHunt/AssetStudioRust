pub mod common_string;
pub mod helper;

use serde::{Deserialize, Serialize};

pub const ALIGN_BYTES_FLAG: i32 = 0x4000;
pub const TYPE_FLAG_IS_ARRAY: i32 = 0x01;
pub const TYPE_FLAG_IS_SHARED_SUBTREE: i32 = 0x20;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypeTreeNode {
    pub type_name: String,
    pub name: String,
    pub byte_size: i32,
    pub index: i32,
    pub type_flags: i32,
    pub version: i32,
    pub meta_flag: i32,
    pub level: i32,
    pub type_str_offset: u32,
    pub name_str_offset: u32,
    pub ref_type_hash: u64,
}

impl TypeTreeNode {
    #[inline]
    pub fn is_aligned(&self) -> bool {
        (self.meta_flag & ALIGN_BYTES_FLAG) != 0
    }

    #[inline]
    pub fn is_shared_subtree(&self) -> bool {
        (self.type_flags & TYPE_FLAG_IS_SHARED_SUBTREE) != 0
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypeTree {
    pub nodes: Vec<TypeTreeNode>,
    #[serde(skip)]
    pub string_buffer: Vec<u8>,
}

impl TypeTree {
    /// Formats the TypeTree schema matching AssetStudio's Asset Classes preview (`\t` * level + `<type> <name> <byteSize> <aligned>`).
    pub fn format_structure(&self) -> String {
        let mut out = String::new();
        for node in &self.nodes {
            for _ in 0..node.level {
                out.push('\t');
            }
            let aligned = if node.is_aligned() { "true" } else { "false" };
            out.push_str(&format!(
                "{} {} {} {}\n",
                node.type_name, node.name, node.byte_size, aligned
            ));
        }
        out
    }
}

#[derive(Debug, Clone, Default)]
pub struct SubTreeInfo {
    pub nodes: Vec<TypeTreeNode>,
    pub dependencies: Vec<String>,
}
