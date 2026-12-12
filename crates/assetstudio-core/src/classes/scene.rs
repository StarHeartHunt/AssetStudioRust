use crate::classes::base::{ComponentBase, EditorExtensionBase};
use crate::classes::PPtr;
use crate::error::Result;
use crate::math::{Quaternion, Vector3};
use crate::serialized::ObjectReader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameObject {
    pub components: Vec<PPtr>,
    pub layer: i32,
    pub name: String,
}

impl GameObject {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let _base = EditorExtensionBase::read(reader)?;
        let comp_count = reader.read_checked_count(4)?;
        let mut components = Vec::with_capacity(comp_count);
        for _ in 0..comp_count {
            if reader.version.lt_tuple2(5, 5) {
                let _first_class_id = reader.read_i32()?;
            }
            components.push(PPtr::read(reader)?);
        }

        let layer = if reader.version.lt_tuple2(2, 1) {
            let _is_active = reader.read_u8()?;
            let l = if reader.version.lt_tuple2(1, 5) {
                reader.read_u16()? as i32
            } else {
                reader.read_u32()? as i32
            };
            let _tag = reader.read_u16()?;
            l
        } else {
            reader.read_i32()?
        };

        if reader.version.is_tuanjie() && reader.version.ge_tuple4(2022, 3, 2, 11) {
            let _has_editor_info = reader.read_bool()?;
            reader.align4();
        }

        let name = if reader.version.ge_tuple2(1, 5) {
            reader.read_aligned_string()?
        } else {
            format!("GameObject {}", reader.path_id)
        };

        Ok(Self {
            components,
            layer,
            name,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Transform {
    pub game_object: PPtr,
    pub local_rotation: Quaternion,
    pub local_position: Vector3,
    pub local_scale: Vector3,
    pub children: Vec<PPtr>,
    pub father: PPtr,
}

impl Transform {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = ComponentBase::read(reader)?;
        let local_rotation = reader.read_quat()?;
        let local_position = reader.read_vec3()?;
        let local_scale = if reader.version.ge_tuple2(1, 5) {
            reader.read_vec3()?
        } else {
            Vector3::ONE
        };
        let child_count = reader.read_checked_count(4)?;
        let mut children = Vec::with_capacity(child_count);
        for _ in 0..child_count {
            children.push(PPtr::read(reader)?);
        }
        let father = PPtr::read(reader)?;

        Ok(Self {
            game_object: base.game_object,
            local_rotation,
            local_position,
            local_scale,
            children,
            father,
        })
    }
}
