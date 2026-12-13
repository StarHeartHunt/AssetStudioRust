use crate::build_target::BuildTarget;
use crate::class_id::ClassIDType;
use crate::error::{AssetStudioError, Result};
use crate::io::resource_reader::ResourceRegistry;
use crate::io::{ByteSource, EndianReader, EndianType};
use crate::logger::Logger;
use crate::options::AssetsManagerOptions;
use crate::serialized::header::{SerializedFileFormatVersion, SerializedFileHeader};
use crate::serialized::types::{
    FileIdentifier, LocalSerializedObjectIdentifier, ObjectInfo, SerializedType,
};
use crate::typetree::common_string::lookup_common_string;
use crate::typetree::helper::read_type_value;
use crate::typetree::{SubTreeInfo, TypeTree, TypeTreeNode};
use crate::unity_version::UnityVersion;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug)]
pub struct SerializedFile {
    pub full_name: String,
    pub original_path: Option<String>,
    pub file_name: String,
    pub source_scope: String,
    pub assets_dir: PathBuf,
    pub source: ByteSource,
    pub header: SerializedFileHeader,
    pub file_endian: EndianType,
    pub version: UnityVersion,
    pub raw_target_platform: i32,
    pub target_platform: BuildTarget,
    pub target_platform_name: String,
    pub enable_type_tree: bool,
    pub types: Vec<Arc<SerializedType>>,
    pub big_id_enabled: i32,
    pub objects: Vec<ObjectInfo>,
    pub script_types: Vec<LocalSerializedObjectIdentifier>,
    pub externals: Vec<FileIdentifier>,
    pub ref_types: Vec<Arc<SerializedType>>,
    pub user_information: String,
    pub detected_legacy_version: Option<UnityVersion>,
    pub has_extracted_typetrees: bool,
    pub shared_subtrees: HashMap<String, Option<SubTreeInfo>>,
}

impl SerializedFile {
    pub fn parse(
        full_name: String,
        original_path: Option<String>,
        source: ByteSource,
        options: &AssetsManagerOptions,
        logger: &dyn Logger,
    ) -> Result<Self> {
        let p = Path::new(original_path.as_deref().unwrap_or(&full_name));
        let file_name = Path::new(&full_name)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| full_name.clone());
        let assets_dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let source_scope = derive_source_scope(&full_name, original_path.as_deref(), &assets_dir);

        let mut reader = EndianReader::new(source.clone(), EndianType::BigEndian);

        let mut metadata_size = reader.read_u32()?;
        let mut file_size = reader.read_u32()? as i64;
        let raw_version = reader.read_u32()?;
        let version_enum = SerializedFileFormatVersion::from_u32(raw_version);
        let mut data_offset = reader.read_u32()? as i64;

        let (endianess, reserved) = if version_enum >= SerializedFileFormatVersion::Unknown9 {
            let e = reader.read_u8()?;
            let mut res = [0u8; 3];
            reader.read_exact(&mut res)?;
            (e, res)
        } else {
            let meta_pos = file_size - i64::from(metadata_size);
            if meta_pos < 16 {
                return Err(AssetStudioError::InvalidData(
                    "invalid legacy metadata offset".into(),
                ));
            }
            reader.set_position(meta_pos as u64);
            let e = reader.read_u8()?;
            (e, [0u8; 3])
        };

        if version_enum >= SerializedFileFormatVersion::LargeFilesSupport {
            metadata_size = reader.read_u32()?;
            file_size = reader.read_i64()?;
            data_offset = reader.read_i64()?;
            let _unknown = reader.read_i64()?;
        }

        let legacy = version_enum < SerializedFileFormatVersion::Unknown9;
        let (metadata_end, data_end) = if legacy {
            (file_size, file_size - i64::from(metadata_size))
        } else {
            (
                reader.position() as i64 + i64::from(metadata_size),
                file_size,
            )
        };
        if file_size < 0
            || file_size as u64 > source.len()
            || !(0..=data_end).contains(&data_offset)
            || (!legacy && metadata_end > data_offset)
        {
            return Err(AssetStudioError::InvalidData(
                "invalid SerializedFile ranges".into(),
            ));
        }
        // Do not let array counts or unterminated strings consume the payload.
        let metadata_start = reader.position();
        reader = EndianReader::new(source.slice(0, metadata_end as u64)?, reader.endian);
        reader.set_position(metadata_start);

        let header = SerializedFileHeader {
            metadata_size,
            file_size,
            version: version_enum,
            raw_version,
            data_offset,
            endianess,
            reserved,
        };

        let file_endian = if endianess == 0 {
            EndianType::LittleEndian
        } else {
            EndianType::BigEndian
        };
        reader.endian = file_endian;

        if raw_version >= SerializedFileFormatVersion::NotTested.raw() {
            logger.warn(format!(
                "SerializedFile format version {raw_version} in {file_name} is newer than tested versions."
            ));
        }

        let mut unity_version = match version_enum {
            SerializedFileFormatVersion::Unsupported => {
                return Err(AssetStudioError::Unsupported(format!(
                    "Unsupported SerializedFile format version {raw_version}"
                )));
            }
            SerializedFileFormatVersion::Unknown2 | SerializedFileFormatVersion::Unknown3 => {
                UnityVersion::new(1, 0, 0)
            }
            SerializedFileFormatVersion::Unknown5 => UnityVersion::new(1, 6, 0),
            SerializedFileFormatVersion::Unknown6 => UnityVersion::new(2, 5, 0),
            _ => UnityVersion::stripped(),
        };

        if version_enum >= SerializedFileFormatVersion::Unknown7 {
            let version_pos = reader.position();
            let ver_str = reader.read_string_to_null(128)?;
            if let Some(parsed) = UnityVersion::try_parse(&ver_str) {
                unity_version = parsed;
            } else if let Some(custom) = &options.game_specific.custom_unity_version {
                unity_version = custom.clone();
                // Reposition past obfuscated version string matching custom length + NUL
                let next_pos = version_pos + custom.full_version.len() as u64 + 1;
                if next_pos <= reader.len() {
                    reader.set_position(next_pos);
                }
            } else {
                logger.warn(format!(
                    "Unable to parse Unity version '{ver_str}' in {file_name}; specify a custom Unity version."
                ));
                return Ok(Self {
                    full_name,
                    original_path,
                    file_name,
                    source_scope,
                    assets_dir,
                    source,
                    header,
                    file_endian,
                    version: UnityVersion::stripped(),
                    raw_target_platform: BuildTarget::UnknownPlatform as i32,
                    target_platform: BuildTarget::UnknownPlatform,
                    target_platform_name: BuildTarget::UnknownPlatform.as_str().to_string(),
                    enable_type_tree: true,
                    types: Vec::new(),
                    big_id_enabled: 0,
                    objects: Vec::new(),
                    script_types: Vec::new(),
                    externals: Vec::new(),
                    ref_types: Vec::new(),
                    user_information: String::new(),
                    detected_legacy_version: None,
                    has_extracted_typetrees: false,
                    shared_subtrees: HashMap::new(),
                });
            }
        }

        let mut raw_target_platform = BuildTarget::UnknownPlatform as i32;
        let mut target_platform = BuildTarget::UnknownPlatform;
        if version_enum >= SerializedFileFormatVersion::Unknown8 {
            raw_target_platform = reader.read_i32()?;
            target_platform = BuildTarget::from_i32(raw_target_platform);
        }

        let enable_type_tree = if version_enum >= SerializedFileFormatVersion::HasTypeTreeHashes {
            reader.read_bool()?
        } else {
            true
        };

        let mut detected_legacy_version: Option<UnityVersion> = None;
        let mut has_extracted_typetrees = false;
        let mut detected_no_target = false;

        // Read Types
        let type_count = reader.read_checked_count(4)?;
        let mut types = Vec::with_capacity(type_count);
        for _ in 0..type_count {
            let st = read_serialized_type(
                &mut reader,
                version_enum,
                enable_type_tree,
                false,
                &mut detected_no_target,
                &mut detected_legacy_version,
                &mut has_extracted_typetrees,
                logger,
            )?;
            types.push(st);
        }

        if detected_no_target {
            target_platform = BuildTarget::NoTarget;
            raw_target_platform = BuildTarget::NoTarget as i32;
        }

        let big_id_enabled = if version_enum >= SerializedFileFormatVersion::Unknown7
            && version_enum < SerializedFileFormatVersion::Unknown14
        {
            reader.read_i32()?
        } else {
            0
        };

        // Read Objects
        let object_count = reader.read_checked_count(20)?;
        let mut objects = Vec::with_capacity(object_count);
        for _ in 0..object_count {
            let path_id = if big_id_enabled != 0 {
                reader.read_i64()?
            } else if version_enum < SerializedFileFormatVersion::Unknown14 {
                reader.read_i32()? as i64
            } else {
                reader.align4();
                reader.read_i64()?
            };

            let mut byte_start = if version_enum >= SerializedFileFormatVersion::LargeFilesSupport {
                reader.read_i64()?
            } else {
                reader.read_u32()? as i64
            };
            let byte_size = reader.read_u32()?;
            if byte_start < 0 || byte_start > data_end - header.data_offset - i64::from(byte_size) {
                return Err(AssetStudioError::InvalidData(format!(
                    "object {path_id} extends outside serialized data"
                )));
            }
            byte_start += header.data_offset;
            let type_id = reader.read_i32()?;

            let (class_id, serialized_type_index) =
                if version_enum < SerializedFileFormatVersion::RefactoredClassId {
                    let cid = reader.read_u16()? as i32;
                    let idx = types.iter().position(|t| t.class_id == type_id);
                    (cid, idx)
                } else {
                    let idx = usize::try_from(type_id).ok().filter(|&i| i < types.len());
                    let cid = idx.map(|i| types[i].class_id).unwrap_or(-1);
                    (cid, idx)
                };

            let is_destroyed = if version_enum < SerializedFileFormatVersion::HasScriptTypeIndex {
                reader.read_u16()?
            } else {
                0
            };

            if version_enum >= SerializedFileFormatVersion::HasScriptTypeIndex
                && version_enum < SerializedFileFormatVersion::RefactorTypeData
            {
                let script_type_index = reader.read_i16()?;
                if let Some(idx) = serialized_type_index {
                    types[idx].script_type_index = script_type_index;
                }
            }

            let stripped = if version_enum == SerializedFileFormatVersion::SupportsStrippedObject
                || version_enum == SerializedFileFormatVersion::RefactoredClassId
            {
                reader.read_u8()?
            } else {
                0
            };

            objects.push(ObjectInfo {
                byte_start,
                byte_size,
                type_id,
                class_id,
                is_destroyed,
                stripped,
                path_id,
                serialized_type_index,
            });
        }

        // Script Types
        let mut script_types = Vec::new();
        if version_enum >= SerializedFileFormatVersion::HasScriptTypeIndex {
            let script_count = reader.read_checked_count(4)?;
            script_types.reserve(script_count);
            for _ in 0..script_count {
                let local_serialized_file_index = reader.read_i32()?;
                let local_identifier_in_file =
                    if version_enum < SerializedFileFormatVersion::Unknown14 {
                        reader.read_i32()? as i64
                    } else {
                        reader.align4();
                        reader.read_i64()?
                    };
                script_types.push(LocalSerializedObjectIdentifier {
                    local_serialized_file_index,
                    local_identifier_in_file,
                });
            }
        }

        // Externals
        let externals_count = reader.read_checked_count(1)?;
        let mut externals = Vec::with_capacity(externals_count.min(1024));
        for _ in 0..externals_count {
            if version_enum >= SerializedFileFormatVersion::Unknown6 {
                let _temp_empty = reader.read_string_to_null(1024)?;
            }
            let (guid, file_type) = if version_enum >= SerializedFileFormatVersion::Unknown5 {
                (reader.read_guid16()?, reader.read_i32()?)
            } else {
                ([0u8; 16], 0)
            };
            let path_name = reader.read_string_to_null(1024)?;
            let ext_file_name = Path::new(&path_name)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path_name.clone());
            externals.push(FileIdentifier {
                guid,
                file_type,
                path_name,
                file_name: ext_file_name,
            });
        }

        // RefTypes (v20+)
        let mut ref_types = Vec::new();
        if version_enum >= SerializedFileFormatVersion::SupportsRefObject {
            let ref_count = reader.read_checked_count(4)?;
            ref_types.reserve(ref_count);
            for _ in 0..ref_count {
                let st = read_serialized_type(
                    &mut reader,
                    version_enum,
                    enable_type_tree,
                    true,
                    &mut detected_no_target,
                    &mut detected_legacy_version,
                    &mut has_extracted_typetrees,
                    logger,
                )?;
                ref_types.push(st);
            }
        }

        // Shared SubTrees (v26+, Unity 6000.7.0b2+)
        let mut shared_subtrees: HashMap<String, Option<SubTreeInfo>> = HashMap::new();
        if version_enum >= SerializedFileFormatVersion::SharedSubTreeSupport {
            let subtree_count = reader.read_checked_count(20)?;
            for _ in 0..subtree_count {
                let hash = reader.read_bytes_hex_upper(16)?;
                let blob_size = reader.read_checked_count(1)?;
                let info = if blob_size > 0 {
                    Some(read_subtree_info(&mut reader, version_enum, logger)?)
                } else {
                    None
                };
                shared_subtrees.insert(hash, info);
            }
        }

        // User Information (v5+)
        let user_information =
            if version_enum >= SerializedFileFormatVersion::Unknown5 && reader.remaining() > 0 {
                reader.read_string_to_null(4096).unwrap_or_default()
            } else {
                String::new()
            };

        if version_enum >= SerializedFileFormatVersion::SharedSubTreeSupport {
            for st in types.iter_mut().chain(&mut ref_types) {
                expand_shared_tree(st, &shared_subtrees, logger);
            }
        }

        // Legacy Unity version auto-detection from BuildSettings (v <= 6)
        if version_enum <= SerializedFileFormatVersion::Unknown6 {
            if let Some(bs_info) = objects
                .iter()
                .find(|o| o.class_id == ClassIDType::BuildSettings as i32)
            {
                let mut bs_reader = EndianReader::new(source.clone(), file_endian);
                bs_reader.set_position(bs_info.byte_start as u64);
                let maybe_ver_str = bs_info
                    .serialized_type_index
                    .and_then(|idx| types[idx].type_tree.as_ref())
                    .and_then(|tt| {
                        read_type_value(tt, &mut bs_reader, &unity_version)
                            .ok()
                            .and_then(|v| {
                                v.get("m_Version")
                                    .and_then(|s| s.as_str())
                                    .map(ToString::to_string)
                            })
                    })
                    .or_else(|| {
                        if bs_info.byte_size >= 8 {
                            bs_reader.set_position(
                                bs_info.byte_start as u64 + bs_info.byte_size as u64 - 8,
                            );
                            bs_reader.read_string_to_null(8).ok()
                        } else {
                            None
                        }
                    });

                if let Some(vs) = maybe_ver_str {
                    if let Some(parsed) = UnityVersion::try_parse(&vs) {
                        detected_legacy_version = Some(if parsed.major == 1 {
                            UnityVersion::new(2, 1, 0)
                        } else {
                            parsed
                        });
                    }
                }
            }
        }

        let target_platform_name =
            BuildTarget::display_name(raw_target_platform, unity_version.is_tuanjie()).to_string();

        Ok(Self {
            full_name,
            original_path,
            file_name,
            source_scope,
            assets_dir,
            source,
            header,
            file_endian,
            version: unity_version,
            raw_target_platform,
            target_platform,
            target_platform_name,
            enable_type_tree,
            types: types.into_iter().map(Arc::new).collect(),
            big_id_enabled,
            objects,
            script_types,
            externals,
            ref_types: ref_types.into_iter().map(Arc::new).collect(),
            user_information,
            detected_legacy_version,
            has_extracted_typetrees,
            shared_subtrees,
        })
    }

    pub fn set_version(&mut self, version: UnityVersion) {
        self.version = version;
        self.target_platform_name =
            BuildTarget::display_name(self.raw_target_platform, self.version.is_tuanjie())
                .to_string();
    }

    /// Resolves Unity 6000.5+ extracted TypeTrees and 6000.7+ extracted Shared SubTrees from resource registry.
    pub fn resolve_extracted_typetrees(
        &mut self,
        registry: &ResourceRegistry,
        logger: &dyn Logger,
    ) {
        if !self.has_extracted_typetrees && self.shared_subtrees.values().all(Option::is_some) {
            return;
        }

        let version = self.header.version;
        for (hash, info) in &mut self.shared_subtrees {
            if info.is_some() {
                continue;
            }
            if let Some(source) = registry.get(hash) {
                let mut reader = EndianReader::new(source, EndianType::LittleEndian);
                match read_subtree_info(&mut reader, version, logger) {
                    Ok(tree) => *info = Some(tree),
                    Err(e) => logger.warn(format!("Cannot read shared subtree {hash}: {e}")),
                }
            }
        }

        self.has_extracted_typetrees = false;
        for st_arc in self.types.iter_mut().chain(&mut self.ref_types) {
            let needs_extract = st_arc.type_tree.is_none() && st_arc.extracted_hash.is_some();
            let needs_expand = st_arc
                .type_tree
                .as_ref()
                .is_some_and(|tt| tt.nodes.iter().any(|n| n.is_shared_subtree()));
            if !needs_extract && !needs_expand {
                continue;
            }
            let st = Arc::make_mut(st_arc);
            if st.type_tree.is_none()
                && let Some(hash) = &st.extracted_hash
            {
                let Some(source) = registry
                    .get_scoped(&self.source_scope, hash)
                    .ok()
                    .flatten()
                    .or_else(|| registry.get(hash))
                else {
                    self.has_extracted_typetrees = true;
                    continue;
                };
                let mut reader = EndianReader::new(source, EndianType::LittleEndian);
                match read_tree_with_dependencies(&mut reader, version, logger) {
                    Ok((tree, dependencies)) => {
                        st.type_tree = Some(tree);
                        st.sub_tree_hashes = dependencies;
                    }
                    Err(e) => {
                        logger.warn(format!("Cannot read extracted TypeTree {hash}: {e}"));
                        self.has_extracted_typetrees = true;
                        continue;
                    }
                }
            }
            expand_shared_tree(st, &self.shared_subtrees, logger);
        }
    }
}

fn derive_source_scope(full_name: &str, original_path: Option<&str>, assets_dir: &Path) -> String {
    let norm_full = full_name.replace('\\', "/");
    if let Some(idx) = norm_full.rfind("!/") {
        let archive = &norm_full[..idx];
        let inner = norm_full[idx + 2..].trim_start_matches('/');
        if let Some(slash) = inner.rfind('/') {
            return format!("{archive}!/{}", &inner[..slash]);
        }
        return archive.to_string();
    }
    if !assets_dir.as_os_str().is_empty() {
        return assets_dir.to_string_lossy().replace('\\', "/");
    }
    if let Some(orig) = original_path {
        if !orig.is_empty() {
            return Path::new(orig)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
        }
    }
    Path::new(&norm_full)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn read_serialized_type(
    reader: &mut EndianReader,
    version_enum: SerializedFileFormatVersion,
    enable_type_tree: bool,
    is_ref_type: bool,
    detected_no_target: &mut bool,
    detected_legacy_version: &mut Option<UnityVersion>,
    has_extracted_typetrees: &mut bool,
    logger: &dyn Logger,
) -> Result<SerializedType> {
    let mut st = SerializedType {
        class_id: reader.read_i32()?,
        script_type_index: -1,
        ..Default::default()
    };

    if version_enum >= SerializedFileFormatVersion::RefactoredClassId {
        st.is_stripped_type = reader.read_bool()?;
    }

    if version_enum >= SerializedFileFormatVersion::RefactorTypeData {
        st.script_type_index = reader.read_i16()?;
    }

    if version_enum >= SerializedFileFormatVersion::HasTypeTreeHashes {
        let has_script_id = (is_ref_type && st.script_type_index >= 0)
            || (version_enum < SerializedFileFormatVersion::RefactoredClassId && st.class_id < 0)
            || (version_enum >= SerializedFileFormatVersion::RefactoredClassId
                && st.class_id == 114);
        if has_script_id {
            st.script_id = Some(reader.read_guid16()?);
        }
        st.old_type_hash = Some(reader.read_guid16()?);
    }

    if enable_type_tree {
        if version_enum >= SerializedFileFormatVersion::ExtractedTypeTreeSupport {
            let tt_hash = reader.read_bytes_hex_upper(16)?;
            let tt_size = reader.read_checked_count(1)?;
            if tt_size != 0 {
                let (tt, dependencies) = read_tree_with_dependencies(reader, version_enum, logger)?;
                st.type_tree = (!tt.nodes.is_empty()).then_some(tt);
                st.sub_tree_hashes = dependencies;
            } else {
                st.extracted_hash = Some(tt_hash);
                *has_extracted_typetrees = true;
            }
        } else if version_enum >= SerializedFileFormatVersion::Unknown12
            || version_enum == SerializedFileFormatVersion::Unknown10
        {
            let tt = read_typetree_blob(reader, version_enum, logger)?;
            st.type_tree = (!tt.nodes.is_empty()).then_some(tt);
        } else {
            let mut nodes = Vec::new();
            read_old_typetree(
                reader,
                version_enum,
                &mut nodes,
                0,
                detected_no_target,
                detected_legacy_version,
            )?;
            st.type_tree = Some(TypeTree {
                nodes,
                string_buffer: Vec::new(),
            });
        }

        if version_enum >= SerializedFileFormatVersion::StoresTypeDependencies {
            if is_ref_type {
                st.klass_name = Some(reader.read_string_to_null(1024)?);
                st.name_space = Some(reader.read_string_to_null(1024)?);
                st.asm_name = Some(reader.read_string_to_null(1024)?);
            } else {
                st.type_dependencies = reader.read_i32_array()?;
            }
        }
    }

    Ok(st)
}

fn read_old_typetree(
    reader: &mut EndianReader,
    version_enum: SerializedFileFormatVersion,
    nodes: &mut Vec<TypeTreeNode>,
    level: i32,
    detected_no_target: &mut bool,
    detected_legacy_version: &mut Option<UnityVersion>,
) -> Result<()> {
    if level > 128 {
        return Err(AssetStudioError::InvalidData(
            "excessive recursive TypeTree depth".into(),
        ));
    }
    let type_name = reader.read_string_to_null(1024)?;
    let name = reader.read_string_to_null(1024)?;
    let byte_size = reader.read_i32()?;
    if version_enum == SerializedFileFormatVersion::Unknown2 {
        let _variable_count = reader.read_i32()?;
    }
    let index = if version_enum != SerializedFileFormatVersion::Unknown3 {
        reader.read_i32()?
    } else {
        0
    };
    let type_flags = reader.read_i32()?;
    let version = reader.read_i32()?;
    let meta_flag = if version_enum != SerializedFileFormatVersion::Unknown3 {
        reader.read_i32()?
    } else {
        0
    };

    if version_enum <= SerializedFileFormatVersion::Unknown6
        && type_name == "PPtr<EditorExtensionImpl>"
    {
        *detected_no_target = true;
    }
    if version_enum == SerializedFileFormatVersion::Unknown5
        && (type_name == "TransformComponent" || type_name == "FileTexture")
        && detected_legacy_version.is_none()
    {
        *detected_legacy_version = Some(UnityVersion::new(1, 2, 0));
    }

    nodes.push(TypeTreeNode {
        type_name,
        name,
        byte_size,
        index,
        type_flags,
        version,
        meta_flag,
        level,
        type_str_offset: 0,
        name_str_offset: 0,
        ref_type_hash: 0,
    });

    let children_count = reader.read_checked_count(18)?;
    for _ in 0..children_count {
        read_old_typetree(
            reader,
            version_enum,
            nodes,
            level + 1,
            detected_no_target,
            detected_legacy_version,
        )?;
    }
    Ok(())
}

fn read_typetree_blob(
    reader: &mut EndianReader,
    version_enum: SerializedFileFormatVersion,
    logger: &dyn Logger,
) -> Result<TypeTree> {
    if version_enum >= SerializedFileFormatVersion::ExtractedTypeTreeSupport {
        let sign = reader.read_i32()?;
        // Some writers emit the literal "tthm", others a file-endian FourCC.
        if sign != i32::from_be_bytes(*b"tthm") && sign != i32::from_le_bytes(*b"tthm") {
            return Err(AssetStudioError::InvalidData(format!(
                "invalid TypeTree signature {sign:#X}"
            )));
        }
        let tt_version = reader.read_i32()?;
        if version_enum < SerializedFileFormatVersion::IndependentTypeTreeVersion
            && tt_version != version_enum.raw() as i32
        {
            logger.warn(format!(
                "TypeTree version {tt_version} != SerializedFile version {}",
                version_enum.raw()
            ));
        }
    }

    let node_size = if version_enum >= SerializedFileFormatVersion::TypeTreeNodeWithTypeFlags {
        32
    } else {
        24
    };
    let num_nodes = reader.read_checked_count(node_size)?;
    let string_buffer_size = reader.read_i32()?;
    if string_buffer_size < 0 {
        return Err(AssetStudioError::InvalidData(format!(
            "negative TypeTree string buffer size {string_buffer_size}"
        )));
    }

    let mut nodes = Vec::with_capacity(num_nodes);
    for _ in 0..num_nodes {
        let version = reader.read_u16()? as i32;
        let level = reader.read_u8()? as i32;
        let type_flags = reader.read_u8()? as i32;
        let type_str_offset = reader.read_u32()?;
        let name_str_offset = reader.read_u32()?;
        let byte_size = reader.read_i32()?;
        let index = reader.read_i32()?;
        let meta_flag = reader.read_i32()?;
        let ref_type_hash =
            if version_enum >= SerializedFileFormatVersion::TypeTreeNodeWithTypeFlags {
                reader.read_u64()?
            } else {
                0
            };

        nodes.push(TypeTreeNode {
            type_name: String::new(),
            name: String::new(),
            byte_size,
            index,
            type_flags,
            version,
            meta_flag,
            level,
            type_str_offset,
            name_str_offset,
            ref_type_hash,
        });
    }

    let string_buffer = reader.read_bytes(string_buffer_size as usize)?;
    for node in &mut nodes {
        node.type_name = resolve_typetree_string(&string_buffer, node.type_str_offset);
        node.name = resolve_typetree_string(&string_buffer, node.name_str_offset);
    }

    Ok(TypeTree {
        nodes,
        string_buffer,
    })
}

fn resolve_typetree_string(buf: &[u8], value: u32) -> String {
    if (value & 0x8000_0000) == 0 {
        let start = value as usize;
        if start >= buf.len() {
            return String::new();
        }
        let end = buf[start..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| start + p)
            .unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[start..end]).into_owned()
    } else {
        let offset = value & 0x7FFF_FFFF;
        lookup_common_string(offset)
            .map(ToString::to_string)
            .unwrap_or_else(|| offset.to_string())
    }
}

fn read_hashes(reader: &mut EndianReader) -> Result<Vec<String>> {
    let count = reader.read_checked_count(16)?;
    (0..count)
        .map(|_| reader.read_bytes_hex_upper(16))
        .collect()
}

fn read_tree_with_dependencies(
    reader: &mut EndianReader,
    version: SerializedFileFormatVersion,
    logger: &dyn Logger,
) -> Result<(TypeTree, Vec<String>)> {
    let tree = read_typetree_blob(reader, version, logger)?;
    let dependencies = if version >= SerializedFileFormatVersion::SharedSubTreeSupport {
        read_hashes(reader)?
    } else {
        Vec::new()
    };
    Ok((tree, dependencies))
}

fn read_subtree_info(
    reader: &mut EndianReader,
    version: SerializedFileFormatVersion,
    logger: &dyn Logger,
) -> Result<SubTreeInfo> {
    let (tree, dependencies) = read_tree_with_dependencies(reader, version, logger)?;
    Ok(SubTreeInfo {
        nodes: tree.nodes,
        dependencies,
    })
}

fn expand_shared_tree(
    st: &mut SerializedType,
    shared: &HashMap<String, Option<SubTreeInfo>>,
    logger: &dyn Logger,
) {
    let Some(tree) = &mut st.type_tree else {
        return;
    };
    if !tree.nodes.iter().any(TypeTreeNode::is_shared_subtree) {
        return;
    }
    // Only publish a complete expansion. An external dependency may arrive
    // on a later load, in which case the original placeholders are needed.
    let mut nodes = Vec::new();
    match expand_nodes(
        &tree.nodes,
        &st.sub_tree_hashes,
        shared,
        &mut Vec::new(),
        &mut nodes,
        0,
    ) {
        Ok(()) => tree.nodes = nodes,
        Err(AssetStudioError::ResourceNotFound(_)) => {}
        Err(e) => {
            logger.warn(format!(
                "Invalid shared tree for class {}: {e}",
                st.class_id
            ));
            st.type_tree = None;
        }
    }
}

fn expand_nodes<'a>(
    nodes: &[TypeTreeNode],
    hashes: &'a [String],
    shared: &'a HashMap<String, Option<SubTreeInfo>>,
    stack: &mut Vec<&'a str>,
    output: &mut Vec<TypeTreeNode>,
    level: i32,
) -> Result<()> {
    for node in nodes {
        let mut copy = node.clone();
        copy.level += level;
        if copy.level > 128 || output.len() >= 1_000_000 {
            return Err(AssetStudioError::InvalidData(
                "excessive shared tree expansion".into(),
            ));
        }
        if !stack.is_empty() {
            copy.index = output
                .last()
                .and_then(|n| n.index.checked_add(1))
                .ok_or_else(|| AssetStudioError::InvalidData("invalid subtree index".into()))?;
        }
        if !node.is_shared_subtree() {
            output.push(copy);
            continue;
        }
        let hash = hashes
            .get(node.ref_type_hash as usize)
            .ok_or_else(|| AssetStudioError::InvalidData("invalid subtree hash index".into()))?;
        if stack.contains(&hash.as_str()) || stack.len() >= 128 {
            return Err(AssetStudioError::InvalidData(
                "recursive shared subtree".into(),
            ));
        }
        let info = shared
            .get(hash)
            .ok_or_else(|| AssetStudioError::InvalidData(format!("unknown subtree {hash}")))?
            .as_ref()
            .ok_or_else(|| AssetStudioError::ResourceNotFound(hash.clone()))?;
        let (root, children) = info
            .nodes
            .split_first()
            .ok_or_else(|| AssetStudioError::InvalidData("empty shared subtree".into()))?;
        copy.type_flags = root.type_flags;
        let child_level = copy.level;
        output.push(copy);
        stack.push(hash);
        expand_nodes(
            children,
            &info.dependencies,
            shared,
            stack,
            output,
            child_level,
        )?;
        stack.pop();
    }
    Ok(())
}
