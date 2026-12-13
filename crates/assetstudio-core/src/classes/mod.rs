pub mod animation;
pub mod base;
pub mod container;
pub mod graphics_format;
pub mod media;
pub mod mesh;
pub mod packed;
pub mod pptr;
pub mod renderer;
pub mod scene;
pub mod script;
pub mod shader;
pub mod sprite;
pub mod texture;

pub use animation::{
    Animation, AnimationClip, Animator, AnimatorController, AnimatorOverrideController, Avatar,
};
pub use container::{
    AssetBundle, AssetBundleManifest, BuildSettings, PlayerSettings, PreloadData, ResourceManager,
    StreamingInfo,
};
pub use graphics_format::GraphicsFormat;
pub use media::{AudioClip, AudioCompressionFormat, FMODSoundType, Font, MovieTexture, TextAsset, VideoClip};
pub use mesh::{BlendShapeData, BoneWeights4, GfxPrimitiveType, Mesh, SubMesh, VertexData};
pub use pptr::{ObjectKey, PPtr};
pub use renderer::{Material, MeshFilter, MeshRenderer, RendererData, SkinnedMeshRenderer, UnityTexEnv};
pub use scene::{GameObject, Transform};
pub use script::{MonoBehaviour, MonoScript};
pub use shader::Shader;
pub use sprite::{
    RenderDataKey, Sprite, SpriteAtlas, SpriteAtlasData, SpriteMeshType, SpritePackingMode,
    SpritePackingRotation, SpriteSettings,
};
pub use texture::{GLTextureSettings, Texture2D, Texture2DArray, TextureFormat};

use crate::class_id::ClassIDType;
use crate::io::resource_reader::ResourceRegistry;
use crate::logger::Logger;
use crate::options::AssetsManagerOptions;
use crate::serialized::ObjectReader;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum ParsedObject {
    GameObject(GameObject),
    Transform(Transform),
    RectTransform(Transform),
    AssetBundle(AssetBundle),
    AssetBundleManifest(AssetBundleManifest),
    ResourceManager(ResourceManager),
    PreloadData(PreloadData),
    BuildSettings(BuildSettings),
    PlayerSettings(PlayerSettings),
    Texture2D(Texture2D),
    Texture2DArray(Texture2DArray),
    Sprite(Sprite),
    SpriteAtlas(SpriteAtlas),
    Mesh(Mesh),
    MeshFilter(MeshFilter),
    MeshRenderer(MeshRenderer),
    SkinnedMeshRenderer(SkinnedMeshRenderer),
    Material(Material),
    AudioClip(AudioClip),
    MovieTexture(MovieTexture),
    VideoClip(VideoClip),
    Font(Font),
    TextAsset(TextAsset),
    Shader(Shader),
    Animation(Animation),
    AnimationClip(AnimationClip),
    Animator(Animator),
    AnimatorController(AnimatorController),
    AnimatorOverrideController(AnimatorOverrideController),
    Avatar(Avatar),
    MonoBehaviour(MonoBehaviour),
    MonoScript(MonoScript),
    NamedObject(String),
    /// Known class whose structured parser failed; raw bytes remain readable for diagnostics/recovery.
    ParseFailed { error: String },
    /// Unimplemented / unsupported class ID (no dedicated converter).
    RawObject,
}

impl ParsedObject {
    #[allow(clippy::too_many_arguments)]
    pub fn parse(
        reader: &mut ObjectReader,
        full_name: &str,
        source_scope: &str,
        assets_dir: &Path,
        registry: &Arc<ResourceRegistry>,
        options: &AssetsManagerOptions,
        logger: &dyn Logger,
    ) -> Self {
        let parse_tt = options.parse_by_typetree;
        let res = match reader.class_type {
            ClassIDType::GameObject => GameObject::read(reader).map(Self::GameObject),
            ClassIDType::Transform => Transform::read(reader).map(Self::Transform),
            ClassIDType::RectTransform => Transform::read(reader).map(Self::RectTransform),
            ClassIDType::AssetBundle => AssetBundle::read(reader).map(Self::AssetBundle),
            ClassIDType::AssetBundleManifest => {
                AssetBundleManifest::read(reader).map(Self::AssetBundleManifest)
            }
            ClassIDType::ResourceManager => {
                ResourceManager::read(reader).map(Self::ResourceManager)
            }
            ClassIDType::PreloadData if reader.version.ge_tuple2(2, 5) => {
                PreloadData::read(reader).map(Self::PreloadData)
            }
            ClassIDType::BuildSettings => BuildSettings::read(reader).map(Self::BuildSettings),
            ClassIDType::PlayerSettings => PlayerSettings::read(reader).map(Self::PlayerSettings),
            ClassIDType::BuildProfilePlayerSettings => {
                PlayerSettings::read_build_profile(reader).map(Self::PlayerSettings)
            }
            ClassIDType::Texture2D => {
                Texture2D::read(reader, source_scope, assets_dir, registry, parse_tt)
                    .map(Self::Texture2D)
            }
            ClassIDType::Texture2DArray => {
                Texture2DArray::read(reader, source_scope, assets_dir, registry, parse_tt)
                    .map(Self::Texture2DArray)
            }
            ClassIDType::Sprite => Sprite::read(reader).map(Self::Sprite),
            ClassIDType::SpriteAtlas => SpriteAtlas::read(reader).map(Self::SpriteAtlas),
            ClassIDType::Mesh => Mesh::read(
                reader,
                source_scope,
                assets_dir,
                registry,
                options.game_specific.meshes.tuanjie_mesh_parsing_mode,
                options.mesh_pre_processing,
            )
            .map(Self::Mesh),
            ClassIDType::MeshFilter => MeshFilter::read(reader).map(Self::MeshFilter),
            ClassIDType::MeshRenderer => {
                MeshRenderer::read(reader, parse_tt).map(Self::MeshRenderer)
            }
            ClassIDType::SkinnedMeshRenderer => {
                SkinnedMeshRenderer::read(reader, parse_tt).map(Self::SkinnedMeshRenderer)
            }
            ClassIDType::Material => Material::read(reader, parse_tt).map(Self::Material),
            ClassIDType::AudioClip => {
                AudioClip::read(reader, full_name, source_scope, assets_dir, registry)
                    .map(Self::AudioClip)
            }
            ClassIDType::MovieTexture if reader.version.ge_major(2) => {
                MovieTexture::read(reader).map(Self::MovieTexture)
            }
            ClassIDType::VideoClip => {
                VideoClip::read(reader, source_scope, assets_dir, registry).map(Self::VideoClip)
            }
            ClassIDType::Font if reader.version.ge_major(3) => Font::read(reader).map(Self::Font),
            ClassIDType::TextAsset => TextAsset::read(reader).map(Self::TextAsset),
            ClassIDType::Shader => Shader::read(reader, parse_tt).map(Self::Shader),
            ClassIDType::Animation => Animation::read(reader).map(Self::Animation),
            ClassIDType::AnimationClip if reader.version.ge_tuple2(1, 5) => {
                AnimationClip::read(reader, parse_tt).map(Self::AnimationClip)
            }
            ClassIDType::Animator => Animator::read(reader).map(Self::Animator),
            ClassIDType::AnimatorController if reader.version.ge_tuple2(1, 5) => {
                AnimatorController::read(reader).map(Self::AnimatorController)
            }
            ClassIDType::AnimatorOverrideController => {
                AnimatorOverrideController::read(reader).map(Self::AnimatorOverrideController)
            }
            ClassIDType::Avatar => Avatar::read(reader).map(Self::Avatar),
            ClassIDType::MonoBehaviour => MonoBehaviour::read(reader).map(Self::MonoBehaviour),
            ClassIDType::MonoScript => MonoScript::read(reader).map(Self::MonoScript),
            _ => {
                // Attempt NamedObject m_Name read via TypeTree if available
                if let Some(tt) = reader
                    .serialized_type
                    .as_ref()
                    .and_then(|s| s.type_tree.as_ref())
                {
                    if tt.nodes.get(1).is_some_and(|n| n.name == "m_Name") {
                        if let Ok(nb) = base::NamedObjectBase::read(reader) {
                            return Self::NamedObject(nb.name);
                        }
                    }
                }
                return Self::RawObject;
            }
        };

        match res {
            Ok(obj) => obj,
            Err(err) => {
                let diag = format!(
                    "Failed to parse {} in {full_name} (PathID={}, Unity {}, offset={}/{}, byte_start={}): {err}",
                    reader.class_type.as_str(),
                    reader.path_id,
                    reader.version,
                    reader.position().saturating_sub(reader.byte_start),
                    reader.byte_size,
                    reader.byte_start,
                );
                logger.warn(diag.clone());
                Self::ParseFailed { error: diag }
            }
        }
    }

    pub fn parse_error(&self) -> Option<&str> {
        match self {
            Self::ParseFailed { error } => Some(error.as_str()),
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::GameObject(o) => Some(&o.name),
            Self::AssetBundle(o) => {
                if !o.asset_bundle_name.is_empty() {
                    Some(&o.asset_bundle_name)
                } else {
                    Some(&o.name)
                }
            }
            Self::AssetBundleManifest(o) => Some(&o.name),
            Self::PreloadData(o) => Some(&o.name),
            Self::Texture2D(o) => Some(&o.name),
            Self::Texture2DArray(o) => Some(&o.name),
            Self::Sprite(o) => Some(&o.name),
            Self::SpriteAtlas(o) => Some(&o.name),
            Self::Mesh(o) => Some(&o.name),
            Self::Material(o) => Some(&o.name),
            Self::AudioClip(o) => Some(&o.name),
            Self::MovieTexture(o) => Some(&o.name),
            Self::VideoClip(o) => Some(&o.name),
            Self::Font(o) => Some(&o.name),
            Self::TextAsset(o) => Some(&o.name),
            Self::Shader(o) => Some(o.display_name()),
            Self::AnimationClip(o) => Some(&o.name),
            Self::AnimatorController(o) => Some(&o.name),
            Self::AnimatorOverrideController(o) => Some(&o.name),
            Self::Avatar(o) => Some(&o.name),
            Self::MonoBehaviour(o) => Some(&o.name),
            Self::MonoScript(o) => Some(&o.name),
            Self::NamedObject(n) => Some(n.as_str()),
            _ => None,
        }
    }

    pub fn streamed_size(&self) -> u64 {
        match self {
            Self::Texture2D(t) if t.image_data.is_external() => t.image_data.size(),
            Self::Texture2DArray(t) if t.image_data.is_external() => t.image_data.size(),
            Self::AudioClip(a) if a.audio_data.is_external() => a.audio_data.size(),
            Self::VideoClip(v) if v.video_data.is_external() => v.video_data.size(),
            _ => 0,
        }
    }
}
