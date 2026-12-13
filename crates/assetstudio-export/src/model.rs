use crate::sink::sanitize_filename_component;
use crate::texture::{ImageFormat, decode_texture2d, encode_image};
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::{
    AnimationClip, Animator, Avatar, ObjectKey, PPtr, ParsedObject, RendererData,
};
use assetstudio_core::math::{Color, Matrix4x4, Quaternion, Vector2, Vector3, Vector4};
use assetstudio_core::{AssetStudioError, AssetsManager, Result};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct ImportedFrame {
    /// Unique identifier within this `ImportedModel` (immune to duplicate names/paths).
    pub node_id: usize,
    /// Originating Unity Transform `ObjectKey`, if backed by a real Transform.
    pub transform_key: Option<ObjectKey>,
    pub name: String,
    pub path: String,
    pub local_position: Vector3,
    pub local_rotation: Quaternion,
    pub local_scale: Vector3,
    pub children: Vec<ImportedFrame>,
}

impl ImportedFrame {
    pub fn find_by_path_mut(&mut self, target: &str) -> Option<&mut ImportedFrame> {
        if self.path == target {
            return Some(self);
        }
        for c in &mut self.children {
            if let Some(f) = c.find_by_path_mut(target) {
                return Some(f);
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct ImportedVertex {
    pub position: Vector3,
    pub normal: Vector3,
    pub tangent: Vector4,
    pub color: Color,
    pub uvs: Vec<Vector2>,
    pub bone_indices: [u16; 4],
    pub weights: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct ImportedSubmesh {
    /// Index into `ImportedModel.materials` (unique identity, immune to duplicate names).
    pub material_index: Option<usize>,
    pub material_name: Option<String>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct ImportedBone {
    /// Target `ImportedFrame.node_id` when resolved directly by Transform identity or hash.
    pub node_id: Option<usize>,
    pub path: String,
    pub matrix: Matrix4x4,
}

#[derive(Debug, Clone)]
pub struct ImportedMorphVertex {
    pub index: u32,
    pub position: Vector3,
    pub normal: Vector3,
}

#[derive(Debug, Clone)]
pub struct ImportedMorphKeyframe {
    pub weight: f32,
    pub has_normals: bool,
    pub vertices: Vec<ImportedMorphVertex>,
}

#[derive(Debug, Clone)]
pub struct ImportedMorphChannel {
    pub name: String,
    pub keyframes: Vec<ImportedMorphKeyframe>,
}

#[derive(Debug, Clone)]
pub struct ImportedMesh {
    /// Owning `ImportedFrame.node_id` in `ImportedModel.root_frame`.
    pub node_id: usize,
    pub path: String,
    pub vertices: Vec<ImportedVertex>,
    pub submeshes: Vec<ImportedSubmesh>,
    pub bones: Vec<ImportedBone>,
    pub morphs: Vec<ImportedMorphChannel>,
    pub has_normal: bool,
    pub has_uv: [bool; 8],
    pub has_tangent: bool,
    pub has_color: bool,
}

#[derive(Debug, Clone)]
pub struct ImportedMaterialTexture {
    /// Index into `ImportedModel.textures`.
    pub texture_index: usize,
    pub name: String,
    /// 0 = Diffuse, 1 = NormalMap, 2 = Specular, 3 = Bump
    pub dest: i32,
    pub offset: Vector2,
    pub scale: Vector2,
}

#[derive(Debug, Clone)]
pub struct ImportedMaterial {
    pub name: String,
    pub object_key: ObjectKey,
    pub diffuse: Color,
    pub ambient: Color,
    pub specular: Color,
    pub emissive: Color,
    pub reflection: Color,
    pub shininess: f32,
    pub transparency: f32,
    pub textures: Vec<ImportedMaterialTexture>,
}

#[derive(Debug, Clone)]
pub struct ImportedTexture {
    pub name: String,
    pub mime_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct AnimKeyVec3 {
    pub time: f32,
    pub value: Vector3,
}

#[derive(Debug, Clone)]
pub struct AnimKeyF32 {
    pub time: f32,
    pub value: f32,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedAnimationTrack {
    /// Target `ImportedFrame.node_id` when uniquely resolved.
    pub node_id: Option<usize>,
    pub path: String,
    pub translations: Vec<AnimKeyVec3>,
    pub rotations: Vec<AnimKeyVec3>, // XYZ Euler degrees in RH coords
    pub scalings: Vec<AnimKeyVec3>,
    pub blend_shapes: HashMap<String, Vec<AnimKeyF32>>,
}

#[derive(Debug, Clone)]
pub struct ImportedAnimation {
    pub name: String,
    pub sample_rate: f32,
    pub tracks: Vec<ImportedAnimationTrack>,
}

#[derive(Debug, Clone)]
pub struct ImportedModel {
    pub root_frame: ImportedFrame,
    pub meshes: Vec<ImportedMesh>,
    pub materials: Vec<ImportedMaterial>,
    pub textures: Vec<ImportedTexture>,
    pub animations: Vec<ImportedAnimation>,
}

/// Converts Unity GameObject / Animator hierarchies and AnimationClips into right-handed `ImportedModel`.
pub struct ModelConverter<'a> {
    manager: &'a AssetsManager,
    image_format: ImageFormat,
    next_node_id: usize,
    transform_to_node_id: HashMap<ObjectKey, usize>,
    node_id_to_path: HashMap<usize, String>,
    path_to_node_ids: HashMap<String, Vec<usize>>,
    bone_path_hash: HashMap<u32, Vec<(usize, String)>>,
    morph_channel_names: HashMap<u32, String>,
    meshes: Vec<ImportedMesh>,
    materials: Vec<ImportedMaterial>,
    material_indices: HashMap<ObjectKey, usize>,
    textures: Vec<ImportedTexture>,
    texture_indices: HashMap<ObjectKey, usize>,
    used_tex_names: HashSet<String>,
    avatar: Option<Avatar>,
    isolate_subtrees: bool,
    subtrees: Vec<HashSet<usize>>,
    subtree_avatars: Vec<Option<Avatar>>,
    bound_animations: Vec<(ObjectKey, Option<String>, Option<usize>)>,
    failed_meshes: usize,
    mesh_errors: Vec<String>,
}

impl<'a> ModelConverter<'a> {
    pub fn convert_game_object(
        manager: &'a AssetsManager,
        go_key: ObjectKey,
        image_format: ImageFormat,
        explicit_clips: Option<&[ObjectKey]>,
    ) -> Result<ImportedModel> {
        let mut conv = Self::new(manager, image_format);
        let animator_key = manager
            .game_object_links
            .get(&go_key)
            .and_then(|l| l.animator);

        let (root_frame, subtree_idx) = if let Some(ak) = animator_key {
            conv.init_with_animator(ak)?
        } else {
            conv.init_with_game_object(go_key, true)?
        };

        let animators: Vec<(ObjectKey, Option<usize>)> = animator_key
            .map(|ak| vec![(ak, Some(subtree_idx))])
            .unwrap_or_default();
        if conv.meshes.is_empty() && conv.failed_meshes > 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "Model conversion failed: {} mesh(es) could not be processed ({})",
                conv.failed_meshes,
                conv.mesh_errors.join("; ")
            )));
        }
        let animations = conv.collect_and_convert_animations(&animators, explicit_clips);
        Ok(ImportedModel {
            root_frame,
            meshes: conv.meshes,
            materials: conv.materials,
            textures: conv.textures,
            animations,
        })
    }

    pub fn convert_animator(
        manager: &'a AssetsManager,
        animator_key: ObjectKey,
        image_format: ImageFormat,
        explicit_clips: Option<&[ObjectKey]>,
    ) -> Result<ImportedModel> {
        let mut conv = Self::new(manager, image_format);
        let (root_frame, subtree_idx) = conv.init_with_animator(animator_key)?;
        if conv.meshes.is_empty() && conv.failed_meshes > 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "Model conversion failed: {} mesh(es) could not be processed ({})",
                conv.failed_meshes,
                conv.mesh_errors.join("; ")
            )));
        }
        let animations =
            conv.collect_and_convert_animations(&[(animator_key, Some(subtree_idx))], explicit_clips);
        Ok(ImportedModel {
            root_frame,
            meshes: conv.meshes,
            materials: conv.materials,
            textures: conv.textures,
            animations,
        })
    }

    pub fn convert_merged_game_objects(
        manager: &'a AssetsManager,
        root_name: &str,
        go_keys: &[ObjectKey],
        image_format: ImageFormat,
        explicit_clips: Option<&[ObjectKey]>,
    ) -> Result<ImportedModel> {
        if go_keys.is_empty() {
            return Err(AssetStudioError::InvalidData(
                "No GameObjects provided for merged model export".into(),
            ));
        }
        let mut conv = Self::new(manager, image_format);
        conv.isolate_subtrees = go_keys.len() > 1;
        let root_id = conv.alloc_node_id();
        let mut root_frame = ImportedFrame {
            node_id: root_id,
            transform_key: None,
            name: root_name.to_string(),
            path: root_name.to_string(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: Vec::new(),
        };
        conv.register_single_frame_lookup(&root_frame);

        let mut animators: Vec<(ObjectKey, Option<usize>)> = Vec::new();
        for &gk in go_keys {
            conv.avatar = None;
            let animator_key = manager.game_object_links.get(&gk).and_then(|l| l.animator);
            let child_res = if let Some(ak) = animator_key {
                conv.init_with_animator(ak)
            } else {
                conv.init_with_game_object(gk, true)
            };
            match child_res {
                Ok((child, subtree_idx)) => {
                    if let Some(ak) = animator_key {
                        animators.push((ak, Some(subtree_idx)));
                    }
                    root_frame.children.push(child);
                }
                Err(e) => {
                    manager.logger.warn(format!(
                        "Skipping GameObject ({}, {}) during merged model conversion: {e}",
                        gk.file_index, gk.path_id
                    ));
                }
            }
        }
        if root_frame.children.is_empty() {
            return Err(AssetStudioError::ResourceNotFound(
                "None of the selected GameObjects could be converted into a model".into(),
            ));
        }
        if conv.meshes.is_empty() && conv.failed_meshes > 0 {
            return Err(AssetStudioError::InvalidData(format!(
                "Merged model conversion failed: {} mesh(es) could not be processed ({})",
                conv.failed_meshes,
                conv.mesh_errors.join("; ")
            )));
        }
        let animations = conv.collect_and_convert_animations(&animators, explicit_clips);
        Ok(ImportedModel {
            root_frame,
            meshes: conv.meshes,
            materials: conv.materials,
            textures: conv.textures,
            animations,
        })
    }

    fn new(manager: &'a AssetsManager, image_format: ImageFormat) -> Self {
        Self {
            manager,
            image_format,
            next_node_id: 1,
            transform_to_node_id: HashMap::new(),
            node_id_to_path: HashMap::new(),
            path_to_node_ids: HashMap::new(),
            bone_path_hash: HashMap::new(),
            morph_channel_names: HashMap::new(),
            meshes: Vec::new(),
            materials: Vec::new(),
            material_indices: HashMap::new(),
            textures: Vec::new(),
            texture_indices: HashMap::new(),
            used_tex_names: HashSet::new(),
            avatar: None,
            isolate_subtrees: false,
            subtrees: Vec::new(),
            subtree_avatars: Vec::new(),
            bound_animations: Vec::new(),
            failed_meshes: 0,
            mesh_errors: Vec::new(),
        }
    }

    fn alloc_node_id(&mut self) -> usize {
        let id = self.next_node_id;
        self.next_node_id += 1;
        id
    }

    fn init_with_animator(&mut self, animator_key: ObjectKey) -> Result<(ImportedFrame, usize)> {
        let anim: Animator = match self.manager.objects.get(&animator_key).map(|o| &o.parsed) {
            Some(ParsedObject::Animator(a)) => a.clone(),
            _ => return Err(AssetStudioError::InvalidData("object is not Animator".into())),
        };
        if let Some(av_key) = self.manager.resolve_pptr(animator_key.file_index, anim.avatar) {
            if let Some(ParsedObject::Avatar(av)) = self.manager.objects.get(&av_key).map(|o| &o.parsed)
            {
                self.avatar = Some(av.clone());
            }
        }
        let go_key = self
            .manager
            .resolve_pptr(animator_key.file_index, anim.game_object)
            .ok_or_else(|| {
                AssetStudioError::ResourceNotFound("Animator GameObject not found".into())
            })?;
        self.init_with_game_object(go_key, anim.has_transform_hierarchy)
    }

    fn init_with_game_object(
        &mut self,
        go_key: ObjectKey,
        has_transform_hierarchy: bool,
    ) -> Result<(ImportedFrame, usize)> {
        let trans_key = self
            .manager
            .game_object_links
            .get(&go_key)
            .and_then(|l| l.transform)
            .ok_or_else(|| {
                AssetStudioError::ResourceNotFound("GameObject has no Transform".into())
            })?;

        // Track Transform -> node_id mappings for this subtree (and its ancestor chain)
        let mut local_transform_map: HashMap<ObjectKey, usize> = HashMap::new();

        let (root_frame, target_parent_path) = if !has_transform_hierarchy {
            let mut rf = self.build_frame_recursive(trans_key, "", true, &mut local_transform_map)?;
            self.deoptimize_transform_hierarchy(&mut rf);
            (rf, String::new())
        } else {
            // Reconstruct ancestor Transform chain up to scene root (matching AssetStudio / AssetStudioMod
            // `ModelConverter.cs:122-145`) so exporting a child node preserves world transform & bone paths!
            let mut ancestor_keys = Vec::new();
            let mut visited = HashSet::new();
            visited.insert(trans_key);
            let mut cur_key = trans_key;
            while let Some(ParsedObject::Transform(t) | ParsedObject::RectTransform(t)) =
                self.manager.objects.get(&cur_key).map(|o| &o.parsed)
            {
                let Some(father_key) = self.manager.resolve_pptr(cur_key.file_index, t.father) else {
                    break;
                };
                if !visited.insert(father_key) {
                    break;
                }
                ancestor_keys.push(father_key);
                cur_key = father_key;
            }
            ancestor_keys.reverse();

            if ancestor_keys.is_empty() {
                let rf = self.build_frame_recursive(trans_key, "", true, &mut local_transform_map)?;
                (rf, String::new())
            } else {
                let mut parent_path = String::new();
                let mut ancestor_frames = Vec::with_capacity(ancestor_keys.len());
                for ak in ancestor_keys {
                    let af = self.build_frame_recursive(
                        ak,
                        &parent_path,
                        false,
                        &mut local_transform_map,
                    )?;
                    parent_path = af.path.clone();
                    ancestor_frames.push(af);
                }
                let target_frame = self.build_frame_recursive(
                    trans_key,
                    &parent_path,
                    true,
                    &mut local_transform_map,
                )?;
                let mut top = target_frame;
                for mut anc in ancestor_frames.into_iter().rev() {
                    anc.children.push(top);
                    top = anc;
                }
                (top, parent_path)
            }
        };

        self.register_frame_tree(&root_frame);
        let subtree_idx = self.subtrees.len();
        self.subtrees.push(collect_subtree_node_ids(&root_frame));
        self.subtree_avatars.push(self.avatar.clone());
        self.collect_meshes_recursive(
            trans_key,
            &target_parent_path,
            &local_transform_map,
            subtree_idx,
        )?;
        Ok((root_frame, subtree_idx))
    }

    fn build_frame_recursive(
        &mut self,
        trans_key: ObjectKey,
        parent_path: &str,
        recurse_children: bool,
        local_map: &mut HashMap<ObjectKey, usize>,
    ) -> Result<ImportedFrame> {
        let trans = match self.manager.objects.get(&trans_key).map(|o| &o.parsed) {
            Some(ParsedObject::Transform(t) | ParsedObject::RectTransform(t)) => t.clone(),
            _ => return Err(AssetStudioError::InvalidData("expected Transform".into())),
        };
        let go_name = self
            .manager
            .resolve_pptr(trans_key.file_index, trans.game_object)
            .and_then(|gk| self.manager.objects.get(&gk))
            .and_then(|o| o.parsed.name())
            .unwrap_or("Node")
            .to_string();

        let path = if parent_path.is_empty() {
            go_name.clone()
        } else {
            format!("{parent_path}/{go_name}")
        };

        let node_id = self.alloc_node_id();
        local_map.insert(trans_key, node_id);
        self.transform_to_node_id.insert(trans_key, node_id);

        let mut children = Vec::new();
        if recurse_children {
            for &ch_ptr in &trans.children {
                if let Some(ch_key) = self.manager.resolve_pptr(trans_key.file_index, ch_ptr) {
                    if !local_map.contains_key(&ch_key) {
                        if let Ok(ch_frame) =
                            self.build_frame_recursive(ch_key, &path, true, local_map)
                        {
                            children.push(ch_frame);
                        }
                    }
                }
            }
        }

        // Coordinate conversion: Unity LH -> RH X-mirror
        Ok(ImportedFrame {
            node_id,
            transform_key: Some(trans_key),
            name: go_name,
            path,
            local_position: Vector3::new(
                -trans.local_position.x,
                trans.local_position.y,
                trans.local_position.z,
            ),
            local_rotation: Quaternion::new(
                trans.local_rotation.x,
                -trans.local_rotation.y,
                -trans.local_rotation.z,
                trans.local_rotation.w,
            ),
            local_scale: trans.local_scale,
            children,
        })
    }

    fn deoptimize_transform_hierarchy(&mut self, root_frame: &mut ImportedFrame) {
        let Some(avatar) = self.avatar.clone() else {
            return;
        };
        let ids = &avatar.avatar_skeleton.ids;
        let pose = &avatar.default_pose;
        let root_prefix = root_frame.path.clone();
        for i in 1..ids.len() {
            let Some(rel_path) = avatar.find_bone_path(ids[i]) else {
                continue;
            };
            let full_path = format!("{root_prefix}/{rel_path}");
            if root_frame.find_by_path_mut(&full_path).is_some() {
                continue;
            }
            let (parent_full, leaf_name) = match rel_path.rfind('/') {
                Some(idx) => (
                    format!("{root_prefix}/{}", &rel_path[..idx]),
                    &rel_path[idx + 1..],
                ),
                None => (root_prefix.clone(), rel_path),
            };
            let xf = pose.get(i).cloned().unwrap_or_default();
            let node_id = self.alloc_node_id();
            let frame = ImportedFrame {
                node_id,
                transform_key: None,
                name: leaf_name.to_string(),
                path: full_path,
                local_position: Vector3::new(-xf.t.x, xf.t.y, xf.t.z),
                local_rotation: Quaternion::new(xf.q.x, -xf.q.y, -xf.q.z, xf.q.w),
                local_scale: xf.s,
                children: Vec::new(),
            };
            if let Some(parent) = root_frame.find_by_path_mut(&parent_full) {
                parent.children.push(frame);
            }
        }
    }

    fn register_single_frame_lookup(&mut self, frame: &ImportedFrame) {
        self.node_id_to_path
            .insert(frame.node_id, frame.path.clone());
        self.path_to_node_ids
            .entry(frame.path.clone())
            .or_default()
            .push(frame.node_id);

        let mut suffix = frame.path.as_str();
        loop {
            let h = crc32fast::hash(suffix.as_bytes());
            let entries = self.bone_path_hash.entry(h).or_default();
            if !entries.iter().any(|(nid, _)| *nid == frame.node_id) {
                entries.push((frame.node_id, frame.path.clone()));
            }
            match suffix.find('/') {
                Some(idx) => suffix = &suffix[idx + 1..],
                None => break,
            }
        }
    }

    fn register_frame_tree(&mut self, frame: &ImportedFrame) {
        self.register_single_frame_lookup(frame);
        for c in &frame.children {
            self.register_frame_tree(c);
        }
    }

    fn collect_meshes_recursive(
        &mut self,
        trans_key: ObjectKey,
        parent_path: &str,
        local_map: &HashMap<ObjectKey, usize>,
        subtree_idx: usize,
    ) -> Result<()> {
        let trans = match self.manager.objects.get(&trans_key).map(|o| &o.parsed) {
            Some(ParsedObject::Transform(t) | ParsedObject::RectTransform(t)) => t.clone(),
            _ => return Ok(()),
        };
        let Some(go_key) = self.manager.resolve_pptr(trans_key.file_index, trans.game_object)
        else {
            return Ok(());
        };
        let go_name = self
            .manager
            .objects
            .get(&go_key)
            .and_then(|o| o.parsed.name())
            .unwrap_or("Node")
            .to_string();
        let path = if parent_path.is_empty() {
            go_name.clone()
        } else {
            format!("{parent_path}/{go_name}")
        };
        let Some(&node_id) = local_map
            .get(&trans_key)
            .or_else(|| self.transform_to_node_id.get(&trans_key))
        else {
            return Ok(());
        };

        if let Some(links) = self.manager.game_object_links.get(&go_key).cloned() {
            if let (Some(mr_key), Some(mf_key)) = (links.mesh_renderer, links.mesh_filter) {
                if let (
                    Some(ParsedObject::MeshRenderer(mr)),
                    Some(ParsedObject::MeshFilter(mf)),
                ) = (
                    self.manager.objects.get(&mr_key).map(|o| &o.parsed),
                    self.manager.objects.get(&mf_key).map(|o| &o.parsed),
                ) {
                    if let Some(mesh_key) = self.manager.resolve_pptr(mf_key.file_index, mf.mesh) {
                        self.convert_mesh_renderer(
                            node_id,
                            &path,
                            mesh_key,
                            mr_key.file_index,
                            &mr.renderer,
                            None,
                            local_map,
                            subtree_idx,
                        );
                    } else if !mf.mesh.is_null() {
                        let msg = format!(
                            "MeshFilter on '{path}' references missing Mesh (file_id={}, path_id={})",
                            mf.mesh.file_id, mf.mesh.path_id
                        );
                        self.manager.logger.warn(format!("Skipping {msg}"));
                        self.failed_meshes += 1;
                        self.mesh_errors.push(msg);
                    }
                }
            }

            if let Some(smr_key) = links.skinned_mesh_renderer {
                if let Some(ParsedObject::SkinnedMeshRenderer(smr)) =
                    self.manager.objects.get(&smr_key).map(|o| &o.parsed)
                {
                    if let Some(mesh_key) = self.manager.resolve_pptr(smr_key.file_index, smr.mesh)
                    {
                        self.convert_mesh_renderer(
                            node_id,
                            &path,
                            mesh_key,
                            smr_key.file_index,
                            &smr.renderer,
                            Some((smr_key.file_index, &smr.bones)),
                            local_map,
                            subtree_idx,
                        );
                    } else if !smr.mesh.is_null() {
                        let msg = format!(
                            "SkinnedMeshRenderer on '{path}' references missing Mesh (file_id={}, path_id={})",
                            smr.mesh.file_id, smr.mesh.path_id
                        );
                        self.manager.logger.warn(format!("Skipping {msg}"));
                        self.failed_meshes += 1;
                        self.mesh_errors.push(msg);
                    }
                }
            }

            if let Some(anim_key) = links.animation {
                if let Some(ParsedObject::Animation(anim)) =
                    self.manager.objects.get(&anim_key).map(|o| &o.parsed)
                {
                    for &cp in &anim.animations {
                        if let Some(ck) = self.manager.resolve_pptr(anim_key.file_index, cp) {
                            self.bound_animations
                                .push((ck, Some(path.clone()), Some(subtree_idx)));
                        }
                    }
                }
            }
        }

        for &ch_ptr in &trans.children {
            if let Some(ch_key) = self.manager.resolve_pptr(trans_key.file_index, ch_ptr) {
                self.collect_meshes_recursive(ch_key, &path, local_map, subtree_idx)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn convert_mesh_renderer(
        &mut self,
        node_id: usize,
        node_path: &str,
        mesh_key: ObjectKey,
        renderer_file_idx: usize,
        renderer: &RendererData,
        smr_bones: Option<(usize, &[PPtr])>,
        local_map: &HashMap<ObjectKey, usize>,
        subtree_idx: usize,
    ) {
        let mut mesh = match self.manager.objects.get(&mesh_key) {
            Some(obj) => match &obj.parsed {
                ParsedObject::Mesh(m) => m.clone(),
                ParsedObject::ParseFailed { error, .. } => {
                    let msg = format!(
                        "mesh ({}, {}) parse failed: {error}",
                        mesh_key.file_index, mesh_key.path_id
                    );
                    self.manager.logger.warn(format!("Skipping {msg}"));
                    self.failed_meshes += 1;
                    self.mesh_errors.push(msg);
                    return;
                }
                _ => return,
            },
            None => {
                let msg = format!(
                    "mesh ({}, {}) not found",
                    mesh_key.file_index, mesh_key.path_id
                );
                self.manager.logger.warn(format!("Skipping {msg}"));
                self.failed_meshes += 1;
                self.mesh_errors.push(msg);
                return;
            }
        };
        if let Err(e) = mesh.process_data() {
            let msg = format!(
                "mesh '{}' ({}, {}) failed to process vertex data: {e}",
                mesh.name, mesh_key.file_index, mesh_key.path_id
            );
            self.manager.logger.warn(format!("Skipping {msg}"));
            self.failed_meshes += 1;
            self.mesh_errors.push(msg);
            return;
        }
        let vcount = mesh.vertex_count.max(0) as usize;
        if vcount == 0 || mesh.vertices.is_empty() {
            return;
        }

        let v_comp = (mesh.vertices.len() / vcount).max(3);
        let has_normal = mesh.normals.len() >= vcount * 3;
        let n_comp = if has_normal {
            (mesh.normals.len() / vcount).max(3)
        } else {
            3
        };
        let has_tangent = mesh.tangents.len() == vcount * 4;
        let has_color = mesh.colors.len() >= vcount * 3;
        let c_comp = if has_color {
            (mesh.colors.len() / vcount).max(3)
        } else {
            4
        };
        let mut has_uv = [false; 8];
        let mut uv_comps = [2usize; 8];
        for ch in 0..8 {
            if mesh.uvs[ch].len() >= vcount * 2 {
                has_uv[ch] = true;
                uv_comps[ch] = (mesh.uvs[ch].len() / vcount).max(2);
            }
        }

        let mut vertices = Vec::with_capacity(vcount);
        for i in 0..vcount {
            let position = Vector3::new(
                -mesh.vertices[i * v_comp],
                mesh.vertices[i * v_comp + 1],
                mesh.vertices[i * v_comp + 2],
            );
            let normal = if has_normal {
                Vector3::new(
                    -mesh.normals[i * n_comp],
                    mesh.normals[i * n_comp + 1],
                    mesh.normals[i * n_comp + 2],
                )
            } else {
                Vector3::new(0.0, 1.0, 0.0)
            };
            let tangent = if has_tangent {
                Vector4::new(
                    -mesh.tangents[i * 4],
                    mesh.tangents[i * 4 + 1],
                    mesh.tangents[i * 4 + 2],
                    mesh.tangents[i * 4 + 3],
                )
            } else {
                Vector4::ZERO
            };
            let color = if has_color {
                Color::new(
                    mesh.colors[i * c_comp],
                    mesh.colors[i * c_comp + 1],
                    mesh.colors[i * c_comp + 2],
                    if c_comp >= 4 {
                        mesh.colors[i * c_comp + 3]
                    } else {
                        1.0
                    },
                )
            } else {
                Color::new(1.0, 1.0, 1.0, 1.0)
            };
            let mut uvs = Vec::new();
            for ch in 0..8 {
                if has_uv[ch] {
                    let c = uv_comps[ch];
                    uvs.push(Vector2::new(
                        mesh.uvs[ch][i * c],
                        mesh.uvs[ch][i * c + 1],
                    ));
                }
            }
            let (bone_indices, weights) = if let Some(s) = mesh.skin.get(i) {
                (
                    [
                        s.bone_index[0].clamp(0, u16::MAX as i32) as u16,
                        s.bone_index[1].clamp(0, u16::MAX as i32) as u16,
                        s.bone_index[2].clamp(0, u16::MAX as i32) as u16,
                        s.bone_index[3].clamp(0, u16::MAX as i32) as u16,
                    ],
                    s.weight,
                )
            } else {
                ([0; 4], [0.0; 4])
            };
            vertices.push(ImportedVertex {
                position,
                normal,
                tangent,
                color,
                uvs,
                bone_indices,
                weights,
            });
        }

        // Convert submeshes & materials (bound by unique material_index)
        let first_sm = renderer.static_batch_info.first_sub_mesh as usize;
        let sm_count = renderer.static_batch_info.sub_mesh_count as usize;
        let mut submeshes = Vec::new();
        for sm_i in 0..mesh.sub_meshes.len() {
            if sm_count > 0 && (sm_i < first_sm || sm_i >= first_sm + sm_count) {
                continue;
            }
            if !renderer.subset_indices.is_empty()
                && !renderer.subset_indices.contains(&(sm_i as u32))
            {
                continue;
            }
            let tris = mesh.get_submesh_triangles(sm_i);
            let mut indices = Vec::with_capacity(tris.len());
            for tri in tris.chunks_exact(3) {
                indices.push(tri[2]);
                indices.push(tri[1]);
                indices.push(tri[0]);
            }
            let mat_idx = sm_i.saturating_sub(first_sm);
            let material_index = renderer
                .materials
                .get(mat_idx)
                .and_then(|&mp| self.manager.resolve_pptr(renderer_file_idx, mp))
                .and_then(|mk| self.convert_material(mk));
            let material_name = material_index.map(|idx| self.materials[idx].name.clone());
            submeshes.push(ImportedSubmesh {
                material_index,
                material_name,
                indices,
            });
        }

        // Bones & bind poses — prefer direct Transform ObjectKey -> node_id binding!
        let mut bones = Vec::new();
        let isolate_subtree = self.isolate_subtrees || self.subtrees.len() > 1;
        if let Some((smr_file, bone_ptrs)) = smr_bones {
            let convert_mat = Matrix4x4::scale(Vector3::new(-1.0, 1.0, 1.0));
            if !bone_ptrs.is_empty() && bone_ptrs.len() == mesh.bind_pose.len() {
                for (i, &bp) in bone_ptrs.iter().enumerate() {
                    let resolved_tk = self.manager.resolve_pptr(smr_file, bp);
                    let bone_node_id = resolved_tk.and_then(|tk| {
                        local_map.get(&tk).copied().or_else(|| {
                            if isolate_subtree {
                                None
                            } else {
                                self.transform_to_node_id.get(&tk).copied()
                            }
                        })
                    });
                    let mut bpath = bone_node_id
                        .and_then(|nid| self.node_id_to_path.get(&nid).cloned())
                        .or_else(|| resolved_tk.and_then(|tk| self.resolve_transform_path(tk)))
                        .unwrap_or_else(|| format!("bone_{i}"));
                    if isolate_subtree && bone_node_id.is_none() {
                        // Never allow FBX/GLB global path fallback to hijack another merged character's bone!
                        bpath = format!("__unresolved_subtree_{subtree_idx}/{bpath}");
                    }
                    let m = convert_mat.mul(mesh.bind_pose[i]).mul(convert_mat);
                    bones.push(ImportedBone {
                        node_id: bone_node_id,
                        path: bpath,
                        matrix: m,
                    });
                }
            } else if !mesh.bone_name_hashes.is_empty()
                && mesh.bone_name_hashes.len() == mesh.bind_pose.len()
            {
                for (i, &h) in mesh.bone_name_hashes.iter().enumerate() {
                    let (bone_node_id, mut bpath) = self.resolve_bone_hash(h, Some(subtree_idx));
                    if isolate_subtree && bone_node_id.is_none() {
                        bpath = format!("__unresolved_subtree_{subtree_idx}/{bpath}");
                    }
                    let m = convert_mat.mul(mesh.bind_pose[i]).mul(convert_mat);
                    bones.push(ImportedBone {
                        node_id: bone_node_id,
                        path: bpath,
                        matrix: m,
                    });
                }
            }
        }

        // Blend shapes / morph targets
        let mut morphs = Vec::new();
        for ch in &mesh.shapes.channels {
            let hash = crc32fast::hash(format!("blendShape.{}", ch.name).as_bytes());
            let clean_name = ch
                .name
                .rsplit('.')
                .next()
                .unwrap_or(&ch.name)
                .to_string();
            self.morph_channel_names.insert(hash, clean_name.clone());

            let mut keyframes = Vec::new();
            for f in 0..ch.frame_count.max(0) as usize {
                let s_idx = ch.frame_index.max(0) as usize + f;
                let Some(shape) = mesh.shapes.shapes.get(s_idx) else {
                    continue;
                };
                let weight = mesh.shapes.full_weights.get(s_idx).copied().unwrap_or(100.0);
                let start = shape.first_vertex as usize;
                let end = (start + shape.vertex_count as usize).min(mesh.shapes.vertices.len());
                let mut mverts = Vec::with_capacity(end.saturating_sub(start));
                for mv in &mesh.shapes.vertices[start..end] {
                    if let Some(base_v) = vertices.get(mv.index as usize) {
                        mverts.push(ImportedMorphVertex {
                            index: mv.index,
                            position: Vector3::new(
                                base_v.position.x - mv.vertex.x,
                                base_v.position.y + mv.vertex.y,
                                base_v.position.z + mv.vertex.z,
                            ),
                            normal: Vector3::new(-mv.normal.x, mv.normal.y, mv.normal.z),
                        });
                    }
                }
                keyframes.push(ImportedMorphKeyframe {
                    weight,
                    has_normals: shape.has_normals,
                    vertices: mverts,
                });
            }
            morphs.push(ImportedMorphChannel {
                name: clean_name,
                keyframes,
            });
        }

        self.meshes.push(ImportedMesh {
            node_id,
            path: node_path.to_string(),
            vertices,
            submeshes,
            bones,
            morphs,
            has_normal,
            has_uv,
            has_tangent,
            has_color,
        });
    }

    fn resolve_transform_path(&self, trans_key: ObjectKey) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = Some(trans_key);
        let mut guard = 0;
        while let Some(tk) = cur {
            guard += 1;
            if guard > 256 {
                break;
            }
            let (ParsedObject::Transform(t) | ParsedObject::RectTransform(t)) =
                &self.manager.objects.get(&tk)?.parsed
            else {
                break;
            };
            let name = self
                .manager
                .resolve_pptr(tk.file_index, t.game_object)
                .and_then(|gk| self.manager.objects.get(&gk))
                .and_then(|o| o.parsed.name())
                .unwrap_or("Node")
                .to_string();
            parts.push(name);
            cur = self.manager.resolve_pptr(tk.file_index, t.father);
        }
        parts.reverse();
        Some(parts.join("/"))
    }

    fn resolve_bone_hash(&self, hash: u32, subtree_idx: Option<usize>) -> (Option<usize>, String) {
        let subtree_nodes = subtree_idx.and_then(|idx| self.subtrees.get(idx));
        let isolate_subtree =
            subtree_nodes.is_some() && (self.isolate_subtrees || self.subtrees.len() > 1);
        if let Some(matches) = self.bone_path_hash.get(&hash) {
            if let Some(scope) = subtree_nodes {
                let scoped: Vec<&(usize, String)> = matches
                    .iter()
                    .filter(|(nid, _)| scope.contains(nid))
                    .collect();
                if !scoped.is_empty() {
                    if scoped.len() > 1 {
                        self.manager.logger.warn(format!(
                            "Ambiguous bone/track path hash {hash:#010X}: matches {} nodes in subtree (using '{}')",
                            scoped.len(),
                            scoped[0].1
                        ));
                    }
                    return (Some(scoped[0].0), scoped[0].1.clone());
                }
                // In merged multi-character models, never escape into another character's subtree!
                if isolate_subtree {
                    if let Some(av) = subtree_idx
                        .and_then(|idx| self.subtree_avatars.get(idx))
                        .and_then(|av| av.as_ref())
                    {
                        if let Some(p) = av.find_bone_path(hash) {
                            let nid = self
                                .path_to_node_ids
                                .get(p)
                                .and_then(|v| v.iter().copied().find(|nid| scope.contains(nid)));
                            return (nid, p.to_string());
                        }
                    }
                    return (None, format!("unknown {hash}"));
                }
            }
            if matches.len() > 1 {
                self.manager.logger.warn(format!(
                    "Ambiguous bone/track path hash {hash:#010X}: matches {} nodes (using '{}')",
                    matches.len(),
                    matches[0].1
                ));
            }
            if let Some((nid, p)) = matches.first() {
                return (Some(*nid), p.clone());
            }
        }
        let avatar = subtree_idx
            .and_then(|idx| self.subtree_avatars.get(idx))
            .and_then(|av| av.as_ref())
            .or_else(|| if isolate_subtree { None } else { self.avatar.as_ref() });
        if let Some(av) = avatar {
            if let Some(p) = av.find_bone_path(hash) {
                let nid = self.path_to_node_ids.get(p).and_then(|v| {
                    if let Some(scope) = subtree_nodes {
                        v.iter()
                            .copied()
                            .find(|nid| scope.contains(nid))
                            .or_else(|| if isolate_subtree { None } else { v.first().copied() })
                    } else {
                        v.first().copied()
                    }
                });
                return (nid, p.to_string());
            }
        }
        (None, format!("unknown {hash}"))
    }

    fn resolve_path_node_id(&self, path: &str, subtree_idx: Option<usize>) -> Option<usize> {
        let subtree_nodes = subtree_idx.and_then(|idx| self.subtrees.get(idx));
        let isolate_subtree =
            subtree_nodes.is_some() && (self.isolate_subtrees || self.subtrees.len() > 1);
        if let Some(list) = self.path_to_node_ids.get(path) {
            if let Some(scope) = subtree_nodes {
                let scoped: Vec<usize> = list
                    .iter()
                    .copied()
                    .filter(|nid| scope.contains(nid))
                    .collect();
                if !scoped.is_empty() {
                    if scoped.len() > 1 {
                        self.manager.logger.warn(format!(
                            "Ambiguous animation target path '{path}' matches {} nodes in subtree",
                            scoped.len()
                        ));
                    }
                    return Some(scoped[0]);
                }
                if isolate_subtree {
                    return None;
                }
            }
            if list.len() > 1 {
                self.manager.logger.warn(format!(
                    "Ambiguous animation target path '{path}' matches {} nodes",
                    list.len()
                ));
            }
            return list.first().copied();
        }
        None
    }

    fn convert_material(&mut self, mat_key: ObjectKey) -> Option<usize> {
        if let Some(&existing_idx) = self.material_indices.get(&mat_key) {
            return Some(existing_idx);
        }
        let mat = match self.manager.objects.get(&mat_key).map(|o| &o.parsed) {
            Some(ParsedObject::Material(m)) => m.clone(),
            _ => return None,
        };
        let mut diffuse = Color::new(0.8, 0.8, 0.8, 1.0);
        let mut ambient = Color::new(0.2, 0.2, 0.2, 1.0);
        let mut emissive = Color::new(0.0, 0.0, 0.0, 1.0);
        let mut specular = Color::new(0.2, 0.2, 0.2, 1.0);
        let mut reflection = Color::new(0.0, 0.0, 0.0, 1.0);
        let mut shininess = 20.0f32;
        let mut transparency = 0.0f32;

        for (k, c) in &mat.saved_properties.colors {
            match k.as_str() {
                "_Color" | "_BaseColor" => diffuse = *c,
                "_SColor" => ambient = *c,
                "_EmissionColor" => emissive = *c,
                "_SpecularColor" => specular = *c,
                "_ReflectColor" => reflection = *c,
                _ => {}
            }
        }
        for (k, f) in &mat.saved_properties.floats {
            match k.as_str() {
                "_Shininess" => shininess = *f,
                "_Transparency" => transparency = *f,
                _ => {}
            }
        }

        let mut textures = Vec::new();
        for (k, env) in &mat.saved_properties.tex_envs {
            let dest = if k == "_MainTex" || k == "_BaseMap" {
                0
            } else if k == "_BumpMap" {
                3
            } else if k.contains("Specular") {
                2
            } else if k.contains("Normal") {
                1
            } else {
                continue;
            };
            if let Some(tk) = self.manager.resolve_pptr(mat_key.file_index, env.texture) {
                if let Some((tex_idx, tex_name)) = self.convert_texture(tk) {
                    textures.push(ImportedMaterialTexture {
                        texture_index: tex_idx,
                        name: tex_name,
                        dest,
                        offset: env.offset,
                        scale: env.scale,
                    });
                }
            }
        }

        let name = if mat.name.is_empty() {
            format!("Material_{}", mat_key.path_id)
        } else {
            mat.name.clone()
        };
        let mat_idx = self.materials.len();
        self.material_indices.insert(mat_key, mat_idx);
        self.materials.push(ImportedMaterial {
            name,
            object_key: mat_key,
            diffuse,
            ambient,
            specular,
            emissive,
            reflection,
            shininess,
            transparency,
            textures,
        });
        Some(mat_idx)
    }

    fn convert_texture(&mut self, tex_key: ObjectKey) -> Option<(usize, String)> {
        if let Some(&existing_idx) = self.texture_indices.get(&tex_key) {
            return Some((existing_idx, self.textures[existing_idx].name.clone()));
        }
        let tex = match self.manager.objects.get(&tex_key).map(|o| &o.parsed) {
            Some(ParsedObject::Texture2D(t)) => t,
            _ => return None,
        };
        let img = match decode_texture2d(tex, true) {
            Ok(img) => img,
            Err(e) => {
                self.manager.logger.warn(format!(
                    "Skipping texture '{}' ({}, {}): decode failed: {e}",
                    tex.name, tex_key.file_index, tex_key.path_id
                ));
                return None;
            }
        };
        let data = match encode_image(&img, self.image_format) {
            Ok(data) => data,
            Err(e) => {
                self.manager.logger.warn(format!(
                    "Skipping texture '{}' ({}, {}): encode failed: {e}",
                    tex.name, tex_key.file_index, tex_key.path_id
                ));
                return None;
            }
        };
        let raw_base = if tex.name.is_empty() {
            format!("Texture2D_{}", tex_key.path_id)
        } else {
            tex.name.clone()
        };
        // Always sanitize texture filename to prevent path traversal out of model directory
        let base_name = sanitize_filename_component(&raw_base);
        let ext = self.image_format.extension();
        let mut final_name = format!("{base_name}{ext}");
        let mut idx = 1usize;
        while !self.used_tex_names.insert(final_name.to_ascii_lowercase()) {
            final_name = format!("{base_name} ({idx}){ext}");
            idx += 1;
        }
        let mime_type = match self.image_format {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Webp => "image/webp",
            ImageFormat::Bmp => "image/bmp",
            ImageFormat::Tga => "image/x-tga",
        }
        .to_string();
        let tex_idx = self.textures.len();
        self.texture_indices.insert(tex_key, tex_idx);
        self.textures.push(ImportedTexture {
            name: final_name.clone(),
            mime_type,
            data,
        });
        Some((tex_idx, final_name))
    }

    fn collect_and_convert_animations(
        &self,
        animators: &[(ObjectKey, Option<usize>)],
        explicit_clips: Option<&[ObjectKey]>,
    ) -> Vec<ImportedAnimation> {
        let mut clip_keys: Vec<(ObjectKey, Option<String>, Option<usize>)> = Vec::new();
        let mut seen: HashSet<(ObjectKey, Option<usize>)> = HashSet::new();

        if let Some(explicit) = explicit_clips {
            let default_subtree = if self.subtrees.len() == 1 {
                Some(0)
            } else {
                None
            };
            for &ck in explicit {
                if seen.insert((ck, default_subtree)) {
                    clip_keys.push((ck, None, default_subtree));
                }
            }
        } else {
            for &(ak, subtree_idx) in animators {
                if let Some(ParsedObject::Animator(anim)) =
                    self.manager.objects.get(&ak).map(|o| &o.parsed)
                {
                    if let Some(ctrl_key) = self.manager.resolve_pptr(ak.file_index, anim.controller)
                    {
                        self.collect_controller_clips(
                            ctrl_key,
                            subtree_idx,
                            &mut clip_keys,
                            &mut seen,
                        );
                    }
                }
            }
            for (ck, base_path, subtree_idx) in &self.bound_animations {
                if seen.insert((*ck, *subtree_idx)) {
                    clip_keys.push((*ck, base_path.clone(), *subtree_idx));
                }
            }
        }

        let mut out = Vec::new();
        let mut used_names = HashSet::new();
        for (ck, base_path, subtree_idx) in clip_keys {
            if let Some(ParsedObject::AnimationClip(clip)) =
                self.manager.objects.get(&ck).map(|o| &o.parsed)
            {
                let mut anim = self.convert_clip(clip, base_path.as_deref(), subtree_idx);
                let mut name = anim.name.clone();
                let mut i = 1;
                while !used_names.insert(name.clone()) {
                    name = format!("{}_{i}", anim.name);
                    i += 1;
                }
                anim.name = name;
                out.push(anim);
            }
        }
        out
    }

    fn collect_controller_clips(
        &self,
        ctrl_key: ObjectKey,
        subtree_idx: Option<usize>,
        out: &mut Vec<(ObjectKey, Option<String>, Option<usize>)>,
        seen: &mut HashSet<(ObjectKey, Option<usize>)>,
    ) {
        match self.manager.objects.get(&ctrl_key).map(|o| &o.parsed) {
            Some(ParsedObject::AnimatorController(ac)) => {
                for &cp in &ac.animation_clips {
                    if let Some(ck) = self.manager.resolve_pptr(ctrl_key.file_index, cp) {
                        if seen.insert((ck, subtree_idx)) {
                            out.push((ck, None, subtree_idx));
                        }
                    }
                }
            }
            Some(ParsedObject::AnimatorOverrideController(aoc)) => {
                if let Some(base_k) = self.manager.resolve_pptr(ctrl_key.file_index, aoc.controller)
                {
                    self.collect_controller_clips(base_k, subtree_idx, out, seen);
                }
            }
            _ => {}
        }
    }

    fn convert_clip(
        &self,
        clip: &AnimationClip,
        base_path: Option<&str>,
        subtree_idx: Option<usize>,
    ) -> ImportedAnimation {
        let mut track_map: HashMap<(Option<usize>, String), ImportedAnimationTrack> = HashMap::new();
        let prefix = |p: &str| -> String {
            match base_path {
                Some(bp) if !bp.is_empty() && !p.is_empty() => format!("{bp}/{p}"),
                Some(bp) if !bp.is_empty() => bp.to_string(),
                _ => p.to_string(),
            }
        };

        if clip.legacy {
            for c in &clip.position_curves {
                let path = prefix(&c.path);
                let nid = self.resolve_path_node_id(&path, subtree_idx);
                let tr = track_map
                    .entry((nid, path.clone()))
                    .or_insert_with(|| ImportedAnimationTrack {
                        node_id: nid,
                        path,
                        ..Default::default()
                    });
                for k in &c.curve.curve {
                    tr.translations.push(AnimKeyVec3 {
                        time: k.time,
                        value: Vector3::new(-k.value.x, k.value.y, k.value.z),
                    });
                }
            }
            for c in &clip.rotation_curves {
                let path = prefix(&c.path);
                let nid = self.resolve_path_node_id(&path, subtree_idx);
                let tr = track_map
                    .entry((nid, path.clone()))
                    .or_insert_with(|| ImportedAnimationTrack {
                        node_id: nid,
                        path,
                        ..Default::default()
                    });
                for k in &c.curve.curve {
                    let q = Quaternion::new(k.value.x, -k.value.y, -k.value.z, k.value.w);
                    tr.rotations.push(AnimKeyVec3 {
                        time: k.time,
                        value: q.to_euler_xyz_degrees(),
                    });
                }
            }
            for c in &clip.compressed_rotation_curves {
                let path = prefix(&c.path);
                let nid = self.resolve_path_node_id(&path, subtree_idx);
                let tr = track_map
                    .entry((nid, path.clone()))
                    .or_insert_with(|| ImportedAnimationTrack {
                        node_id: nid,
                        path,
                        ..Default::default()
                    });
                let times = c.times.unpack_ints();
                let quats = c.values.unpack_quats();
                let mut t_acc = 0u32;
                for (dt, q) in times.into_iter().zip(quats.into_iter()) {
                    t_acc += dt;
                    let rh_q = Quaternion::new(q.x, -q.y, -q.z, q.w);
                    tr.rotations.push(AnimKeyVec3 {
                        time: t_acc as f32 * 0.01,
                        value: rh_q.to_euler_xyz_degrees(),
                    });
                }
            }
            for c in &clip.euler_curves {
                let path = prefix(&c.path);
                let nid = self.resolve_path_node_id(&path, subtree_idx);
                let tr = track_map
                    .entry((nid, path.clone()))
                    .or_insert_with(|| ImportedAnimationTrack {
                        node_id: nid,
                        path,
                        ..Default::default()
                    });
                for k in &c.curve.curve {
                    tr.rotations.push(AnimKeyVec3 {
                        time: k.time,
                        value: Vector3::new(k.value.x, -k.value.y, -k.value.z),
                    });
                }
            }
            for c in &clip.scale_curves {
                let path = prefix(&c.path);
                let nid = self.resolve_path_node_id(&path, subtree_idx);
                let tr = track_map
                    .entry((nid, path.clone()))
                    .or_insert_with(|| ImportedAnimationTrack {
                        node_id: nid,
                        path,
                        ..Default::default()
                    });
                for k in &c.curve.curve {
                    tr.scalings.push(AnimKeyVec3 {
                        time: k.time,
                        value: k.value,
                    });
                }
            }
            for c in &clip.float_curves {
                if c.class_id == ClassIDType::SkinnedMeshRenderer as i32 {
                    let path = prefix(&c.path);
                    let nid = self.resolve_path_node_id(&path, subtree_idx);
                    let ch_name = c
                        .attribute
                        .rsplit('.')
                        .next()
                        .unwrap_or(&c.attribute)
                        .to_string();
                    let tr = track_map
                        .entry((nid, path.clone()))
                        .or_insert_with(|| ImportedAnimationTrack {
                            node_id: nid,
                            path,
                            ..Default::default()
                        });
                    let keys = tr.blend_shapes.entry(ch_name).or_default();
                    for k in &c.curve.curve {
                        keys.push(AnimKeyF32 {
                            time: k.time,
                            value: k.value,
                        });
                    }
                }
            }
        } else {
            // Generic / MuscleClip (Streamed + Dense + Constant)
            let mc = &clip.muscle_clip;
            let bindings = &clip.clip_binding_constant;
            let stream_count = mc.clip.streamed_clip.curve_count as usize;
            let dense_count = mc.clip.dense_clip.curve_count as usize;

            // 1. StreamedClip
            let frames = mc.clip.streamed_clip.read_frames();
            if frames.len() > 2 {
                for frame in &frames[1..frames.len() - 1] {
                    let mut idx = 0usize;
                    while idx < frame.key_list.len() {
                        let k = &frame.key_list[idx];
                        let curve_i = k.index as usize;
                        if let Some(binding) = bindings.find_binding(curve_i) {
                            let step = self.apply_generic_sample(
                                &mut track_map,
                                binding,
                                frame.time,
                                subtree_idx,
                                |off| frame.key_list.get(idx + off).map(|x| x.value).unwrap_or(0.0),
                            );
                            idx += step;
                        } else {
                            idx += 1;
                        }
                    }
                }
            }

            // 2. DenseClip
            let dc = &mc.clip.dense_clip;
            if dc.frame_count > 0 && dc.curve_count > 0 && dc.sample_rate > 0.0 {
                for f in 0..dc.frame_count as usize {
                    let time = dc.begin_time + (f as f32) / dc.sample_rate;
                    let base = f * dense_count;
                    let mut c = 0usize;
                    while c < dense_count {
                        if let Some(binding) = bindings.find_binding(stream_count + c) {
                            let step = self.apply_generic_sample(
                                &mut track_map,
                                binding,
                                time,
                                subtree_idx,
                                |off| dc.sample_array.get(base + c + off).copied().unwrap_or(0.0),
                            );
                            c += step;
                        } else {
                            c += 1;
                        }
                    }
                }
            }

            // 3. ConstantClip
            let cc = &mc.clip.constant_clip;
            if !cc.data.is_empty() {
                for &time in &[0.0f32, mc.stop_time] {
                    let mut c = 0usize;
                    while c < cc.data.len() {
                        if let Some(binding) = bindings.find_binding(stream_count + dense_count + c)
                        {
                            let step = self.apply_generic_sample(
                                &mut track_map,
                                binding,
                                time,
                                subtree_idx,
                                |off| cc.data.get(c + off).copied().unwrap_or(0.0),
                            );
                            c += step;
                        } else {
                            c += 1;
                        }
                    }
                }
            }
        }

        // In merged multi-character models, drop animation tracks that did not resolve inside
        // their owning subtree so downstream FBX/GLB global path fallbacks can never animate
        // another character's identically named node!
        let isolate_subtree =
            subtree_idx.is_some() && (self.isolate_subtrees || self.subtrees.len() > 1);
        let tracks: Vec<ImportedAnimationTrack> = track_map
            .into_values()
            .filter(|tr| !isolate_subtree || tr.node_id.is_some())
            .collect();
        ImportedAnimation {
            name: clip.name.clone(),
            sample_rate: if clip.sample_rate > 0.0 {
                clip.sample_rate
            } else {
                30.0
            },
            tracks,
        }
    }

    fn apply_generic_sample<F>(
        &self,
        track_map: &mut HashMap<(Option<usize>, String), ImportedAnimationTrack>,
        binding: &assetstudio_core::classes::animation::GenericBinding,
        time: f32,
        subtree_idx: Option<usize>,
        get: F,
    ) -> usize
    where
        F: Fn(usize) -> f32,
    {
        let (nid, path) = self.resolve_bone_hash(binding.path, subtree_idx);
        if binding.type_id == ClassIDType::Transform as i32 {
            let tr = track_map
                .entry((nid, path.clone()))
                .or_insert_with(|| ImportedAnimationTrack {
                    node_id: nid,
                    path,
                    ..Default::default()
                });
            match binding.attribute {
                1 => {
                    tr.translations.push(AnimKeyVec3 {
                        time,
                        value: Vector3::new(-get(0), get(1), get(2)),
                    });
                    3
                }
                2 => {
                    let q = Quaternion::new(get(0), -get(1), -get(2), get(3));
                    tr.rotations.push(AnimKeyVec3 {
                        time,
                        value: q.to_euler_xyz_degrees(),
                    });
                    4
                }
                3 => {
                    tr.scalings.push(AnimKeyVec3 {
                        time,
                        value: Vector3::new(get(0), get(1), get(2)),
                    });
                    3
                }
                4 => {
                    tr.rotations.push(AnimKeyVec3 {
                        time,
                        value: Vector3::new(get(0), -get(1), -get(2)),
                    });
                    3
                }
                _ => 1,
            }
        } else if binding.type_id == ClassIDType::SkinnedMeshRenderer as i32 {
            if let Some(ch_name) = self.morph_channel_names.get(&binding.attribute) {
                let tr = track_map
                    .entry((nid, path.clone()))
                    .or_insert_with(|| ImportedAnimationTrack {
                        node_id: nid,
                        path,
                        ..Default::default()
                    });
                tr.blend_shapes
                    .entry(ch_name.clone())
                    .or_default()
                    .push(AnimKeyF32 {
                        time,
                        value: get(0),
                    });
            }
            1
        } else {
            1
        }
    }
}

fn collect_subtree_node_ids(frame: &ImportedFrame) -> HashSet<usize> {
    fn walk(f: &ImportedFrame, out: &mut HashSet<usize>) {
        out.insert(f.node_id);
        for c in &f.children {
            walk(c, out);
        }
    }
    let mut out = HashSet::new();
    walk(frame, &mut out);
    out
}
