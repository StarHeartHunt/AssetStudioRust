use crate::classes::base::{BehaviourBase, NamedObjectBase};
use crate::classes::PPtr;
use crate::error::Result;
use crate::serialized::ObjectReader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MonoBehaviour {
    pub game_object: PPtr,
    pub enabled: u8,
    pub script: PPtr,
    pub name: String,
    pub data_offset: u64,
}

impl MonoBehaviour {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = BehaviourBase::read(reader)?;
        let script = PPtr::read(reader)?;
        let name = if reader.version.ge_tuple2(2, 1) {
            reader.read_aligned_string()?
        } else {
            String::new()
        };
        let data_offset = reader.position();
        Ok(Self {
            game_object: base.component.game_object,
            enabled: base.enabled,
            script,
            name,
            data_offset,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MonoScript {
    pub name: String,
    pub execution_order: i32,
    pub class_name: String,
    pub name_space: String,
    pub assembly_name: String,
    pub is_editor_script: bool,
}

impl MonoScript {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let mut execution_order = 0;
        if reader.version.ge_tuple2(3, 4) {
            execution_order = reader.read_i32()?;
            if reader.version.lt_major(5) {
                let _hash = reader.read_u32()?;
            } else {
                reader.skip(16)?;
            }
        }
        if reader.version.lt_major(3) {
            let _path_name = reader.read_aligned_string()?;
        }
        let class_name = reader.read_aligned_string()?;
        let name_space = if reader.version.ge_major(3) {
            reader.read_aligned_string()?
        } else {
            String::new()
        };
        let mut assembly_name = String::new();
        let mut is_editor_script = false;
        if reader.version.ge_tuple2(1, 5) {
            assembly_name = reader.read_aligned_string()?;
            if reader.version.lt_tuple2(2018, 2) {
                is_editor_script = reader.read_bool()?;
            }
        }
        Ok(Self {
            name: base.name,
            execution_order,
            class_name,
            name_space,
            assembly_name,
            is_editor_script,
        })
    }
}
