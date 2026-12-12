use crate::classes::base::{NamedObjectBase, ObjectBase};
use crate::classes::PPtr;
use crate::error::Result;
use crate::serialized::ObjectReader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamingInfo {
    pub offset: u64,
    pub size: u32,
    pub path: String,
}

impl StreamingInfo {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let offset = if reader.version.ge_major(2020) {
            reader.read_u64()?
        } else {
            reader.read_u32()? as u64
        };
        let size = reader.read_u32()?;
        let path = reader.read_aligned_string()?;
        Ok(Self { offset, size, path })
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        Self {
            offset: v.get("offset").and_then(|x| x.as_u64()).unwrap_or(0),
            size: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
            path: v
                .get("path")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetInfo {
    pub preload_index: i32,
    pub preload_size: i32,
    pub asset: PPtr,
}

impl AssetInfo {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        Ok(Self {
            preload_index: reader.read_i32()?,
            preload_size: reader.read_i32()?,
            asset: PPtr::read(reader)?,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetBundle {
    pub name: String,
    pub preload_table: Vec<PPtr>,
    pub container: Vec<(String, AssetInfo)>,
    pub main_asset: AssetInfo,
    pub runtime_compatibility: u32,
    pub asset_bundle_name: String,
    pub dependencies: Vec<String>,
    pub is_streamed_scene_asset_bundle: bool,
}

impl AssetBundle {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let preload_count = reader.read_checked_count(4)?;
        let mut preload_table = Vec::with_capacity(preload_count);
        for _ in 0..preload_count {
            preload_table.push(PPtr::read(reader)?);
        }

        let container_count = reader.read_checked_count(4)?;
        let mut container = Vec::with_capacity(container_count);
        for _ in 0..container_count {
            let key = reader.read_aligned_string()?;
            let info = AssetInfo::read(reader)?;
            container.push((key, info));
        }

        let main_asset = AssetInfo::read(reader)?;

        if reader.version.eq_tuple2(5, 4) {
            let cnt = reader.read_checked_count(8)?;
            for _ in 0..cnt {
                let _k = reader.read_i32()?;
                let _v = reader.read_i32()?;
            }
        }

        let runtime_compatibility = if reader.version.ge_tuple2(4, 2) {
            reader.read_u32()?
        } else {
            0
        };

        let mut asset_bundle_name = String::new();
        let mut dependencies = Vec::new();
        let mut is_streamed_scene_asset_bundle = false;
        if reader.version.ge_major(5) {
            asset_bundle_name = reader.read_aligned_string()?;
            dependencies = reader.read_string_array()?;
            is_streamed_scene_asset_bundle = reader.read_bool()?;
        }

        Ok(Self {
            name: base.name,
            preload_table,
            container,
            main_asset,
            runtime_compatibility,
            asset_bundle_name,
            dependencies,
            is_streamed_scene_asset_bundle,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetBundleInfo {
    pub asset_bundle_hash: String,
    pub dependencies: Vec<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssetBundleManifest {
    pub name: String,
    pub asset_bundle_names: Vec<(i32, String)>,
    pub asset_bundles_with_variant: Vec<i32>,
    pub asset_bundle_infos: Vec<(i32, AssetBundleInfo)>,
}

impl AssetBundleManifest {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let names_count = reader.read_checked_count(8)?;
        let mut asset_bundle_names = Vec::with_capacity(names_count);
        for _ in 0..names_count {
            let id = reader.read_i32()?;
            let n = reader.read_aligned_string()?;
            asset_bundle_names.push((id, n));
        }
        let asset_bundles_with_variant = reader.read_i32_array()?;
        let infos_count = reader.read_checked_count(20)?;
        let mut asset_bundle_infos = Vec::with_capacity(infos_count);
        for _ in 0..infos_count {
            let id = reader.read_i32()?;
            let hash = reader.reader.read_bytes_hex_upper(16)?;
            let deps = reader.read_i32_array()?;
            asset_bundle_infos.push((
                id,
                AssetBundleInfo {
                    asset_bundle_hash: hash,
                    dependencies: deps,
                },
            ));
        }
        Ok(Self {
            name: base.name,
            asset_bundle_names,
            asset_bundles_with_variant,
            asset_bundle_infos,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResourceManager {
    pub container: Vec<(String, PPtr)>,
}

impl ResourceManager {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let _base = ObjectBase::read(reader)?;
        let count = reader.read_checked_count(4)?;
        let mut container = Vec::with_capacity(count);
        for _ in 0..count {
            let key = reader.read_aligned_string()?;
            let ptr = PPtr::read(reader)?;
            container.push((key, ptr));
        }
        Ok(Self { container })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PreloadData {
    pub name: String,
    pub assets: Vec<PPtr>,
}

impl PreloadData {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let base = NamedObjectBase::read(reader)?;
        let count = reader.read_checked_count(4)?;
        let mut assets = Vec::with_capacity(count);
        for _ in 0..count {
            assets.push(PPtr::read(reader)?);
        }
        Ok(Self {
            name: base.name,
            assets,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuildSettings {
    pub scenes: Vec<String>,
}

impl BuildSettings {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let _base = ObjectBase::read(reader)?;
        let scenes = reader.read_string_array()?;
        Ok(Self { scenes })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerSettings {
    pub company_name: String,
    pub product_name: String,
}

impl PlayerSettings {
    pub fn read(reader: &mut ObjectReader) -> Result<Self> {
        let _base = ObjectBase::read(reader)?;
        if reader.version.ge_tuple2(3, 0) {
            if reader.version.ge_tuple2(5, 4) {
                reader.skip(16)?; // productGUID
            }
            let _android_profiler = reader.read_bool()?;
            reader.align4();
            let _default_screen_orientation = reader.read_i32()?;
            let _target_device = reader.read_i32()?;
            if reader.version.lt_tuple2(5, 3) {
                if reader.version.lt_major(5) {
                    let _target_platform = reader.read_i32()?;
                    if reader.version.ge_tuple2(4, 6) {
                        let _target_ios_graphics = reader.read_i32()?;
                    }
                }
                let _target_resolution = reader.read_i32()?;
            } else {
                let _use_on_demand_resources = reader.read_bool()?;
                reader.align4();
            }
            if reader.version.ge_tuple2(3, 5) {
                let _accelerometer_frequency = reader.read_i32()?;
            }
        }
        let company_name = reader.read_aligned_string()?;
        let product_name = reader.read_aligned_string()?;
        Ok(Self {
            company_name,
            product_name,
        })
    }

    pub fn read_build_profile(reader: &mut ObjectReader) -> Result<Self> {
        let _base = NamedObjectBase::read(reader)?;
        reader.skip(16)?; // productGUID
        let _ = reader.read_bool()?;
        let _ = reader.read_bool()?;
        let _ = reader.read_bool()?;
        reader.align4();
        let _ = reader.read_i32()?;
        let _ = reader.read_i32()?;
        let _ = reader.read_bool()?;
        reader.align4();
        let _ = reader.read_i32()?;
        let company_name = reader.read_aligned_string()?;
        let product_name = reader.read_aligned_string()?;
        Ok(Self {
            company_name,
            product_name,
        })
    }
}
