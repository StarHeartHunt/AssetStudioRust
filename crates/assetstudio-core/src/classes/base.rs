use crate::build_target::BuildTarget;
use crate::classes::PPtr;
use crate::error::Result;
use crate::serialized::ObjectReader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObjectBase {
    pub hide_flags: u32,
}

impl ObjectBase {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        reader.reset();
        let hide_flags = if reader.platform == BuildTarget::NoTarget {
            reader.read_u32()?
        } else {
            0
        };
        Ok(Self { hide_flags })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EditorExtensionBase {
    pub object: ObjectBase,
    pub prefab_parent_object: PPtr,
    pub prefab_internal: PPtr,
    pub prefab_asset: PPtr,
}

impl EditorExtensionBase {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let object = ObjectBase::read(reader)?;
        let mut prefab_parent_object = PPtr::default();
        let mut prefab_internal = PPtr::default();
        let mut prefab_asset = PPtr::default();
        if reader.platform == BuildTarget::NoTarget {
            prefab_parent_object = PPtr::read(reader)?;
            if reader.version.ge_tuple2(3, 5) {
                prefab_internal = PPtr::read(reader)?;
            }
            if reader.version.ge_tuple2(2018, 3) {
                prefab_asset = PPtr::read(reader)?;
            }
        }
        Ok(Self {
            object,
            prefab_parent_object,
            prefab_internal,
            prefab_asset,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NamedObjectBase {
    pub editor: EditorExtensionBase,
    pub name: String,
}

impl NamedObjectBase {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let editor = EditorExtensionBase::read(reader)?;
        let name = if reader.version.ge_tuple2(1, 5) {
            reader.read_aligned_string()?
        } else {
            String::new()
        };
        Ok(Self { editor, name })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComponentBase {
    pub editor: EditorExtensionBase,
    pub game_object: PPtr,
}

impl ComponentBase {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let editor = EditorExtensionBase::read(reader)?;
        let game_object = PPtr::read(reader)?;
        Ok(Self {
            editor,
            game_object,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BehaviourBase {
    pub component: ComponentBase,
    pub enabled: u8,
}

impl BehaviourBase {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let component = ComponentBase::read(reader)?;
        let enabled = reader.read_u8()?;
        if reader.version.ge_tuple2(2, 1) {
            reader.align4();
        }
        Ok(Self { component, enabled })
    }
}
