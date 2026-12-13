use assetstudio_core::archive::bundle_file::archive_flags;
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::animation::{ConstantClip, GenericBinding, StreamedClip};
use assetstudio_core::classes::{AnimationClip, ObjectKey, ParsedObject, TextureFormat};
use assetstudio_core::math::{Color, Matrix4x4, Quaternion, Vector2, Vector3, Vector4};
use assetstudio_core::options::GameSpecificOptions;
use assetstudio_core::{
    AssetStudioError, AssetsManager, BuildTarget, CompressionType, TuanjieMeshParsingMode,
    UnityVersion,
};
use assetstudio_export::fbx::{export_fbx_with_sink_opts, export_glb_with_sink_opts};
use assetstudio_export::live2d::{
    Live2DMotionMode, Live2DOptions, export_live2d_model_with_context,
};
use assetstudio_export::model::{
    AnimKeyVec3, ImportedAnimation, ImportedAnimationTrack, ImportedBone, ImportedFrame,
    ImportedMaterial, ImportedMaterialTexture, ImportedMesh, ImportedModel, ImportedMorphChannel,
    ImportedMorphKeyframe, ImportedMorphVertex, ImportedSubmesh, ImportedTexture, ImportedVertex,
};
use assetstudio_export::sink::{ExportSink, FsSink, MemorySink};
use assetstudio_export::sprite::{compute_sprite_hash, get_sprite_info, render_sprite};
use assetstudio_export::{
    AssetGroupOption, AssetListQuery, ExportMode, FbxSettings, FilterMode, ImageFormat,
    PreviewPayload, SortColumn, SpriteMaskMode, StudioSession,
};
use base64::Engine as _;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

// =========================================================================
// Shared synthetic Unity binary builders
// =========================================================================

fn write_aligned_string(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    buf.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
    buf.extend_from_slice(bytes);
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn align4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn write_pptr_v5(buf: &mut Vec<u8>, file_id: i32, path_id: i64) {
    buf.extend_from_slice(&file_id.to_le_bytes());
    buf.extend_from_slice(&path_id.to_le_bytes());
}

fn build_serialized_file_v22(
    unity_version: &str,
    obj_blobs: &[(i64, i32, Vec<u8>)],
    externals: &[&str],
) -> Vec<u8> {
    let mut class_ids: Vec<i32> = Vec::new();
    for (_, cid, _) in obj_blobs {
        if !class_ids.contains(cid) {
            class_ids.push(*cid);
        }
    }

    let mut meta = Vec::new();
    meta.extend_from_slice(unity_version.as_bytes());
    meta.push(0);
    meta.extend_from_slice(&(BuildTarget::StandaloneWindows64 as i32).to_le_bytes());
    meta.push(0); // enableTypeTree = false

    meta.extend_from_slice(&(class_ids.len() as i32).to_le_bytes());
    for &cid in &class_ids {
        meta.extend_from_slice(&cid.to_le_bytes());
        meta.push(0); // isStrippedType
        meta.extend_from_slice(&(-1i16).to_le_bytes()); // scriptTypeIndex
        if cid == ClassIDType::MonoBehaviour as i32 {
            meta.extend_from_slice(&[0u8; 16]); // script_id
        }
        meta.extend_from_slice(&[0u8; 16]); // oldTypeHash
    }

    let mut obj_data = Vec::new();
    meta.extend_from_slice(&(obj_blobs.len() as i32).to_le_bytes());
    for (path_id, cid, blob) in obj_blobs {
        while meta.len() % 4 != 0 {
            meta.push(0);
        }
        while obj_data.len() % 8 != 0 {
            obj_data.push(0);
        }
        let byte_start = obj_data.len() as i64;
        obj_data.extend_from_slice(blob);

        let type_idx = class_ids.iter().position(|&c| c == *cid).unwrap() as i32;
        meta.extend_from_slice(&path_id.to_le_bytes());
        meta.extend_from_slice(&byte_start.to_le_bytes());
        meta.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        meta.extend_from_slice(&type_idx.to_le_bytes());
    }

    meta.extend_from_slice(&0i32.to_le_bytes()); // scriptTypes
    meta.extend_from_slice(&(externals.len() as i32).to_le_bytes());
    for ext in externals {
        meta.push(0); // tempEmpty
        meta.extend_from_slice(&[0u8; 16]); // guid
        meta.extend_from_slice(&0i32.to_le_bytes()); // type
        meta.extend_from_slice(ext.as_bytes());
        meta.push(0);
    }
    meta.extend_from_slice(&0i32.to_le_bytes()); // refTypes
    meta.push(0); // userInformation

    let header_len = 48usize;
    let mut data_offset = header_len + meta.len();
    while data_offset % 16 != 0 {
        data_offset += 1;
    }
    let total_size = data_offset + obj_data.len();

    let mut file = Vec::with_capacity(total_size);
    file.extend_from_slice(&0u32.to_be_bytes());
    file.extend_from_slice(&0u32.to_be_bytes());
    file.extend_from_slice(&22u32.to_be_bytes());
    file.extend_from_slice(&0u32.to_be_bytes());
    file.push(0); // LittleEndian
    file.extend_from_slice(&[0u8; 3]);
    file.extend_from_slice(&(meta.len() as u32).to_be_bytes());
    file.extend_from_slice(&(total_size as i64).to_be_bytes());
    file.extend_from_slice(&(data_offset as i64).to_be_bytes());
    file.extend_from_slice(&0i64.to_be_bytes());
    assert_eq!(file.len(), header_len);

    file.extend_from_slice(&meta);
    while file.len() < data_offset {
        file.push(0);
    }
    file.extend_from_slice(&obj_data);
    file
}

fn build_texture2d_blob(
    name: &str,
    width: i32,
    height: i32,
    rgba: &[u8],
    stream_path: Option<(&str, u64, u32)>,
) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    b.extend_from_slice(&4i32.to_le_bytes()); // forcedFallbackFormat
    b.push(0); // downscaleFallback
    b.push(0); // isAlphaOptional
    align4(&mut b);
    b.extend_from_slice(&width.to_le_bytes());
    b.extend_from_slice(&height.to_le_bytes());
    let total_bytes = (width as u32) * (height as u32) * 4;
    b.extend_from_slice(&total_bytes.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes()); // mipsStripped
    b.extend_from_slice(&(TextureFormat::RGBA32 as i32).to_le_bytes());
    b.extend_from_slice(&1i32.to_le_bytes()); // mipCount
    b.push(1); // isReadable
    b.push(0); // isPreProcessed
    b.push(0); // ignoreMipmapLimit
    align4(&mut b);
    write_aligned_string(&mut b, ""); // mipmapLimitGroupName
    b.push(0); // streamingMipmaps
    align4(&mut b);
    b.extend_from_slice(&0i32.to_le_bytes()); // streamingMipmapsPriority
    b.extend_from_slice(&1i32.to_le_bytes()); // imageCount
    b.extend_from_slice(&2i32.to_le_bytes()); // textureDimension
    for val in [1i32, 1, 0, 0, 0, 0] {
        b.extend_from_slice(&val.to_le_bytes());
    }
    b.extend_from_slice(&0i32.to_le_bytes()); // lightmapFormat
    b.extend_from_slice(&1i32.to_le_bytes()); // colorSpace
    b.extend_from_slice(&0i32.to_le_bytes()); // platformBlob
    align4(&mut b);
    if let Some((spath, soff, ssize)) = stream_path {
        b.extend_from_slice(&0i32.to_le_bytes()); // inline image_data = empty
        b.extend_from_slice(&soff.to_le_bytes()); // StreamingInfo.offset (u64 in 2020+)
        b.extend_from_slice(&ssize.to_le_bytes()); // StreamingInfo.size
        write_aligned_string(&mut b, spath);
    } else {
        b.extend_from_slice(&(rgba.len() as i32).to_le_bytes());
        b.extend_from_slice(rgba);
    }
    b
}

fn build_text_asset_blob(name: &str, data: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    b.extend_from_slice(&(data.len() as i32).to_le_bytes());
    b.extend_from_slice(data);
    align4(&mut b);
    b
}

fn build_mesh_blob(name: &str) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    b.extend_from_slice(&1i32.to_le_bytes()); // 1 submesh
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&3u32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&3u32.to_le_bytes());
    for f in [0.0f32, 0.5, 0.0, 1.0, 1.0, 1.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    for _ in 0..4 {
        b.extend_from_slice(&0i32.to_le_bytes());
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&[0u8, 1, 1, 1]);
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&6i32.to_le_bytes());
    for ix in [0u16, 1, 2] {
        b.extend_from_slice(&ix.to_le_bytes());
    }
    align4(&mut b);
    b.extend_from_slice(&3u32.to_le_bytes());
    b.extend_from_slice(&14i32.to_le_bytes());
    for ch in 0..14u8 {
        match ch {
            0 => b.extend_from_slice(&[0, 0, 0, 3]),
            1 => b.extend_from_slice(&[0, 12, 0, 3]),
            4 => b.extend_from_slice(&[0, 24, 0, 2]),
            _ => b.extend_from_slice(&[0, 0, 0, 0]),
        }
    }
    let verts: [[f32; 8]; 3] = [
        [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        [0.5, 1.0, 0.0, 0.0, 0.0, 1.0, 0.5, 1.0],
    ];
    b.extend_from_slice(&96i32.to_le_bytes());
    for v in verts {
        for f in v {
            b.extend_from_slice(&f.to_le_bytes());
        }
    }
    align4(&mut b);
    let write_empty_pfv = |out: &mut Vec<u8>| {
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0.0f32.to_le_bytes());
        out.extend_from_slice(&0.0f32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.push(0);
        align4(out);
    };
    let write_empty_piv = |out: &mut Vec<u8>| {
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.push(0);
        align4(out);
    };
    write_empty_pfv(&mut b);
    write_empty_pfv(&mut b);
    write_empty_pfv(&mut b);
    write_empty_pfv(&mut b);
    write_empty_piv(&mut b);
    write_empty_piv(&mut b);
    write_empty_piv(&mut b);
    write_empty_pfv(&mut b);
    write_empty_piv(&mut b);
    write_empty_piv(&mut b);
    b.extend_from_slice(&0u32.to_le_bytes());
    for f in [0.5f32, 0.5, 0.0, 0.5, 0.5, 0.1] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&1.0f32.to_le_bytes());
    b.extend_from_slice(&1.0f32.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    write_aligned_string(&mut b, "");
    b
}

fn build_material_blob(name: &str, tex_pid: i64) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    write_pptr_v5(&mut b, 0, 0);
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.push(0);
    align4(&mut b);
    b.extend_from_slice(&(-1i32).to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    if tex_pid != 0 {
        b.extend_from_slice(&1i32.to_le_bytes());
        write_aligned_string(&mut b, "_MainTex");
        write_pptr_v5(&mut b, 0, tex_pid);
        for f in [1.0f32, 1.0, 0.0, 0.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
    } else {
        b.extend_from_slice(&0i32.to_le_bytes());
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&1i32.to_le_bytes());
    write_aligned_string(&mut b, "_Color");
    for f in [1.0f32, 0.5, 0.25, 1.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b
}

fn build_game_object_blob(name: &str, components: &[i64]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&(components.len() as i32).to_le_bytes());
    for &c in components {
        write_pptr_v5(&mut b, 0, c);
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    write_aligned_string(&mut b, name);
    b
}

fn build_transform_blob(
    go_pid: i64,
    pos: [f32; 3],
    children: &[i64],
    father: i64,
) -> Vec<u8> {
    let mut b = Vec::new();
    write_pptr_v5(&mut b, 0, go_pid);
    for f in [0.0f32, 0.0, 0.0, 1.0, pos[0], pos[1], pos[2], 1.0, 1.0, 1.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&(children.len() as i32).to_le_bytes());
    for &ch in children {
        write_pptr_v5(&mut b, 0, ch);
    }
    write_pptr_v5(&mut b, 0, father);
    b
}

fn build_mesh_filter_blob(go_pid: i64, mesh_pid: i64) -> Vec<u8> {
    let mut b = Vec::new();
    write_pptr_v5(&mut b, 0, go_pid);
    write_pptr_v5(&mut b, 0, mesh_pid);
    b
}

fn build_mesh_renderer_blob(go_pid: i64, mat_pid: i64) -> Vec<u8> {
    let mut b = Vec::new();
    write_pptr_v5(&mut b, 0, go_pid);
    b.extend_from_slice(&[1, 1, 1, 1, 0, 1, 1, 1, 0, 0]);
    align4(&mut b);
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&65535u16.to_le_bytes());
    b.extend_from_slice(&65535u16.to_le_bytes());
    for _ in 0..8 {
        b.extend_from_slice(&0.0f32.to_le_bytes());
    }
    b.extend_from_slice(&1i32.to_le_bytes());
    write_pptr_v5(&mut b, 0, mat_pid);
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    write_pptr_v5(&mut b, 0, 0);
    write_pptr_v5(&mut b, 0, 0);
    write_pptr_v5(&mut b, 0, 0);
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i16.to_le_bytes());
    b.extend_from_slice(&0i16.to_le_bytes());
    align4(&mut b);
    b
}

fn build_sprite_blob(
    name: &str,
    guid: [u8; 16],
    rd_id: i64,
    atlas_pid: i64,
    tex_pid: i64,
) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    for f in [
        0.0f32, 0.0, 4.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100.0, 0.5, 0.5,
    ] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&0u32.to_le_bytes());
    b.push(0);
    align4(&mut b);
    b.extend_from_slice(&guid);
    b.extend_from_slice(&rd_id.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    write_pptr_v5(&mut b, 0, atlas_pid);
    // SpriteRenderData
    write_pptr_v5(&mut b, 0, tex_pid);
    write_pptr_v5(&mut b, 0, 0);
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    align4(&mut b);
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    align4(&mut b);
    b.extend_from_slice(&0i32.to_le_bytes());
    for f in [0.0f32, 0.0, 4.0, 4.0, 0.0, 0.0, 0.0, 0.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&2u32.to_le_bytes());
    for f in [1.0f32, 0.0, 1.0, 0.0, 1.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b
}

fn build_sprite_atlas_blob(
    name: &str,
    packed_sprite_pid: i64,
    guid: [u8; 16],
    rd_id: i64,
    atlas_tex_pid: i64,
    is_variant: bool,
) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    // m_PackedSprites
    b.extend_from_slice(&1i32.to_le_bytes());
    write_pptr_v5(&mut b, 0, packed_sprite_pid);
    // m_PackedSpriteNamesToIndex
    b.extend_from_slice(&1i32.to_le_bytes());
    write_aligned_string(&mut b, "HeroSprite");
    // m_RenderDataMap (1 entry)
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&guid);
    b.extend_from_slice(&rd_id.to_le_bytes());
    // SpriteAtlasData
    write_pptr_v5(&mut b, 0, atlas_tex_pid);
    write_pptr_v5(&mut b, 0, 0);
    for f in [0.0f32, 0.0, 4.0, 4.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&1.0f32.to_le_bytes()); // downscaleMultiplier
    b.extend_from_slice(&3u32.to_le_bytes()); // settingsRaw: packed=1 | Rectangle=2
    b.extend_from_slice(&0i32.to_le_bytes()); // secondaryTextures
    // m_Tag + m_IsVariant
    write_aligned_string(&mut b, "tag");
    b.push(u8::from(is_variant));
    align4(&mut b);
    b
}

fn build_asset_bundle_blob(
    name: &str,
    preload_table: &[i64],
    containers: &[(&str, i32, i32, i64)],
) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, name);
    b.extend_from_slice(&(preload_table.len() as i32).to_le_bytes());
    for &pid in preload_table {
        write_pptr_v5(&mut b, 0, pid);
    }
    b.extend_from_slice(&(containers.len() as i32).to_le_bytes());
    for &(path, pre_idx, pre_sz, asset_pid) in containers {
        write_aligned_string(&mut b, path);
        b.extend_from_slice(&pre_idx.to_le_bytes());
        b.extend_from_slice(&pre_sz.to_le_bytes());
        write_pptr_v5(&mut b, 0, asset_pid);
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes());
    write_pptr_v5(&mut b, 0, 0);
    b.extend_from_slice(&1u32.to_le_bytes());
    write_aligned_string(&mut b, name);
    b.extend_from_slice(&0i32.to_le_bytes());
    b.push(0);
    b
}

fn build_unityfs_bundle_multi(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut raw_data = Vec::new();
    let mut node_infos = Vec::new();
    for (name, data) in entries {
        let off = raw_data.len() as i64;
        raw_data.extend_from_slice(data);
        node_infos.push((*name, off, data.len() as i64));
    }

    let comp_block = lz4_flex::block::compress(&raw_data);

    let mut bi = Vec::new();
    bi.extend_from_slice(&[0u8; 16]);
    bi.extend_from_slice(&1i32.to_be_bytes());
    bi.extend_from_slice(&(raw_data.len() as u32).to_be_bytes());
    bi.extend_from_slice(&(comp_block.len() as u32).to_be_bytes());
    bi.extend_from_slice(&2u16.to_be_bytes()); // LZ4
    bi.extend_from_slice(&(node_infos.len() as i32).to_be_bytes());
    for (name, off, sz) in node_infos {
        bi.extend_from_slice(&off.to_be_bytes());
        bi.extend_from_slice(&sz.to_be_bytes());
        bi.extend_from_slice(&4u32.to_be_bytes());
        bi.extend_from_slice(name.as_bytes());
        bi.push(0);
    }

    let comp_bi = lz4_flex::block::compress(&bi);
    let flags: u32 = 2 | archive_flags::BLOCKS_AND_DIRECTORY_INFO_COMBINED;

    let mut bundle = Vec::new();
    bundle.extend_from_slice(b"UnityFS\0");
    bundle.extend_from_slice(&7u32.to_be_bytes());
    bundle.extend_from_slice(b"5.x.x\0");
    bundle.extend_from_slice(b"2022.3.20f1\0");
    let size_pos = bundle.len();
    bundle.extend_from_slice(&0i64.to_be_bytes());
    bundle.extend_from_slice(&(comp_bi.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&(bi.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&flags.to_be_bytes());
    while bundle.len() % 16 != 0 {
        bundle.push(0);
    }
    bundle.extend_from_slice(&comp_bi);
    bundle.extend_from_slice(&comp_block);

    let total_len = bundle.len() as i64;
    bundle[size_pos..size_pos + 8].copy_from_slice(&total_len.to_be_bytes());
    bundle
}

fn build_web_file(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut header = Vec::new();
    header.extend_from_slice(b"UnityWebData1.0\0");
    let head_len_pos = header.len();
    header.extend_from_slice(&0i32.to_le_bytes());

    let mut table_len = 0usize;
    for (path, _) in entries {
        table_len += 12 + path.len();
    }
    let head_len = header.len() + table_len;
    header[head_len_pos..head_len_pos + 4].copy_from_slice(&(head_len as i32).to_le_bytes());

    let mut offset = head_len as i32;
    let mut body = Vec::new();
    for (path, data) in entries {
        header.extend_from_slice(&offset.to_le_bytes());
        header.extend_from_slice(&(data.len() as i32).to_le_bytes());
        header.extend_from_slice(&(path.len() as i32).to_le_bytes());
        header.extend_from_slice(path.as_bytes());
        offset += data.len() as i32;
        body.extend_from_slice(data);
    }
    header.extend_from_slice(&body);
    header
}

fn solid_rgba(r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    for _ in 0..16 {
        out.extend_from_slice(&[r, g, b, a]);
    }
    out
}

fn build_hero_scene_sf() -> Vec<u8> {
    let blobs = vec![
        (3, ClassIDType::Texture2D as i32, build_texture2d_blob("HeroTex", 4, 4, &solid_rgba(220, 40, 20, 255), None)),
        (5, ClassIDType::Mesh as i32, build_mesh_blob("TestTriangle")),
        (6, ClassIDType::Material as i32, build_material_blob("HeroMat", 3)),
        (10, ClassIDType::GameObject as i32, build_game_object_blob("HeroRoot", &[11, 12, 13])),
        (11, ClassIDType::Transform as i32, build_transform_blob(10, [1.0, 2.0, 3.0], &[], 0)),
        (12, ClassIDType::MeshFilter as i32, build_mesh_filter_blob(10, 5)),
        (13, ClassIDType::MeshRenderer as i32, build_mesh_renderer_blob(10, 6)),
    ];
    build_serialized_file_v22("2022.3.20f1", &blobs, &[])
}

// =========================================================================
// Item 01: Overwrite protection, path containment & deterministic parallel export
// =========================================================================

#[test]
fn item_01_split_objects_overwrite_false_preserves_existing_and_containment() {
    let sf = build_hero_scene_sf();
    let bundle = build_unityfs_bundle_multi(&[("CAB-hero", &sf)]);
    let tmp = tempfile::tempdir().unwrap();
    let bundle_path = tmp.path().join("hero.bundle");
    std::fs::write(&bundle_path, &bundle).unwrap();

    let mut session = StudioSession::new();
    session.load_paths(&[bundle_path]).unwrap();

    // P0 repro: pre-existing HeroRoot/HeroRoot.glb must NEVER be clobbered when overwrite=false
    let out = tmp.path().join("out");
    std::fs::create_dir_all(out.join("HeroRoot")).unwrap();
    std::fs::write(out.join("HeroRoot/HeroRoot.glb"), b"KEEP").unwrap();

    session.export_options.overwrite_existing_files = false;
    let sum = session.export_all_scene_objects_split(&out, true).unwrap();
    assert_eq!(sum.exported, 1);
    assert_eq!(sum.failed, 0);
    assert_eq!(std::fs::read(out.join("HeroRoot/HeroRoot.glb")).unwrap(), b"KEEP");
    let alt = out.join("HeroRoot (1)/HeroRoot.glb");
    assert!(alt.is_file(), "expected sibling HeroRoot (1)/HeroRoot.glb");
    assert!(std::fs::read(&alt).unwrap().starts_with(b"glTF"));

    // When overwrite=true, existing HeroRoot/HeroRoot.glb is intentionally updated
    session.export_options.overwrite_existing_files = true;
    let sum2 = session.export_all_scene_objects_split(&out, true).unwrap();
    assert_eq!(sum2.exported, 1);
    assert!(std::fs::read(out.join("HeroRoot/HeroRoot.glb")).unwrap().starts_with(b"glTF"));

    // Path traversal inside asset name / container path MUST stay strictly inside out_dir
    let evil_blobs = vec![
        (1, ClassIDType::TextAsset as i32, build_text_asset_blob("../../outside_escape", b"safe")),
        (
            2,
            ClassIDType::AssetBundle as i32,
            build_asset_bundle_blob("b", &[], &[("../../../evil/dir/note.txt", 0, 0, 1)]),
        ),
    ];
    let evil_sf = build_serialized_file_v22("2022.3.20f1", &evil_blobs, &[]);
    let mut s_evil = StudioSession::new();
    s_evil.load_from_memory("evil.assets".into(), evil_sf).unwrap();
    s_evil.export_options.asset_group_option = AssetGroupOption::ContainerPathFull;
    let contained = tmp.path().join("sandbox/out");
    std::fs::create_dir_all(&contained).unwrap();
    let ids: Vec<usize> = (0..s_evil.assets.len()).collect();
    let res = s_evil.export_by_ids(&ids, &contained, ExportMode::Convert).unwrap();
    assert_eq!(res.failed, 0, "errors: {:?}", res.errors);
    assert!(!tmp.path().join("outside_escape.txt").exists());
    assert!(!tmp.path().join("evil").exists());

    // Deterministic duplicate naming under Rayon parallel export (matches MemorySink)
    let dup_blobs = vec![
        (1, ClassIDType::TextAsset as i32, build_text_asset_blob("Dup", b"one")),
        (2, ClassIDType::TextAsset as i32, build_text_asset_blob("Dup", b"two")),
        (3, ClassIDType::TextAsset as i32, build_text_asset_blob("Dup", b"three")),
    ];
    let dup_sf = build_serialized_file_v22("2022.3.20f1", &dup_blobs, &[]);
    let mut s_dup = StudioSession::new();
    s_dup.load_from_memory("dup.assets".into(), dup_sf).unwrap();
    s_dup.export_options.parallel_export = true;
    s_dup.export_options.overwrite_existing_files = false;
    let dup_ids: Vec<usize> = (0..s_dup.assets.len()).collect();
    let disk_dir = tmp.path().join("dup_disk");
    let sum_disk = s_dup.export_by_ids(&dup_ids, &disk_dir, ExportMode::Convert).unwrap();
    let (sum_mem, mem_files) = s_dup.export_by_ids_to_memory(&dup_ids, ExportMode::Convert).unwrap();
    assert_eq!(sum_disk.exported, 3);
    assert_eq!(sum_mem.exported, 3);
    assert_eq!(std::fs::read(disk_dir.join("TextAsset/Dup.txt")).unwrap(), b"one");
    assert_eq!(std::fs::read(disk_dir.join("TextAsset/Dup #1.txt")).unwrap(), b"two");
    assert_eq!(std::fs::read(disk_dir.join("TextAsset/Dup #2.txt")).unwrap(), b"three");
    assert_eq!(mem_files.get("TextAsset/Dup.txt").unwrap(), b"one");
    assert_eq!(mem_files.get("TextAsset/Dup #1.txt").unwrap(), b"two");
    assert_eq!(mem_files.get("TextAsset/Dup #2.txt").unwrap(), b"three");
}

// =========================================================================
// Item 02: Archive extract preserves relative paths, skips existing, accurate counts
// =========================================================================

#[test]
fn item_02_archive_extract_preserves_dirs_skips_existing_and_rejects_traversal() {
    let web_bytes = build_web_file(&[("a/name.txt", b"first"), ("b/name.txt", b"second")]);
    let bundle_bytes = build_unityfs_bundle_multi(&[("a/name.txt", b"first"), ("b/name.txt", b"second")]);

    let tmp = tempfile::tempdir().unwrap();
    let mgr = AssetsManager::new();

    for (label, archive_bytes) in [("web", web_bytes), ("bundle", bundle_bytes)] {
        let archive_path = tmp.path().join(format!("{label}.pack"));
        std::fs::write(&archive_path, &archive_bytes).unwrap();
        let out_dir = tmp.path().join(format!("{label}_out"));

        let s1 = mgr.extract_archive_file_with_options(&archive_path, &out_dir, false).unwrap();
        assert_eq!(s1.extracted, 2, "{label}");
        assert_eq!(s1.skipped, 0, "{label}");
        assert_eq!(s1.failed, 0, "{label}");
        assert_eq!(std::fs::read(out_dir.join("a/name.txt")).unwrap(), b"first");
        assert_eq!(std::fs::read(out_dir.join("b/name.txt")).unwrap(), b"second");

        // User edits a/name.txt; overwrite=false must NOT clobber it
        std::fs::write(out_dir.join("a/name.txt"), b"user_edit").unwrap();
        let s2 = mgr.extract_archive_file_with_options(&archive_path, &out_dir, false).unwrap();
        assert_eq!(s2.extracted, 0);
        assert_eq!(s2.skipped, 2);
        assert_eq!(std::fs::read(out_dir.join("a/name.txt")).unwrap(), b"user_edit");

        // overwrite=true restores it
        let s3 = mgr.extract_archive_file_with_options(&archive_path, &out_dir, true).unwrap();
        assert_eq!(s3.extracted, 2);
        assert_eq!(std::fs::read(out_dir.join("a/name.txt")).unwrap(), b"first");

        // In-memory bytes API preserves full paths too
        let mem_entries = mgr.extract_archive_bytes(label, archive_bytes).unwrap();
        assert_eq!(mem_entries.len(), 2);
        assert_eq!(mem_entries[0], ("a/name.txt".to_string(), b"first".to_vec()));
        assert_eq!(mem_entries[1], ("b/name.txt".to_string(), b"second".to_vec()));
    }

    // Traversal entry inside WebFile is rejected
    let evil_web = build_web_file(&[("../escape.txt", b"bad")]);
    assert!(mgr.extract_archive_bytes("evil.web", evil_web).is_err());
}

// =========================================================================
// Item 03: Split files never mutate input dir & validate contiguity/canonicality
// =========================================================================

#[test]
fn item_03_split_files_never_mutate_input_dir_and_validate_contiguity() {
    let sf = build_hero_scene_sf();
    let bundle = build_unityfs_bundle_multi(&[("CAB-split", &sf)]);
    let c1 = bundle.len() / 3;
    let c2 = (bundle.len() * 2) / 3;
    let p0 = &bundle[..c1];
    let p1 = &bundle[c1..c2];
    let p2 = &bundle[c2..];

    let tmp = tempfile::tempdir().unwrap();
    let in_dir = tmp.path().join("splits");
    std::fs::create_dir_all(&in_dir).unwrap();
    std::fs::write(in_dir.join("game.bundle.split0"), p0).unwrap();
    std::fs::write(in_dir.join("game.bundle.split2"), p2).unwrap();

    // Missing .split1 -> must fail AND leave zero merged files in input dir!
    let mut mgr = AssetsManager::new();
    assert!(mgr.load_files_and_folders(&[in_dir.clone()]).is_err());
    assert!(
        !in_dir.join("game.bundle").exists(),
        "loading split files must never create merged files in input directory"
    );

    // Non-canonical .split01 must be rejected too
    std::fs::write(in_dir.join("game.bundle.split01"), p1).unwrap();
    let mut mgr_nc = AssetsManager::new();
    assert!(mgr_nc.load_files_and_folders(&[in_dir.clone()]).is_err());
    std::fs::remove_file(in_dir.join("game.bundle.split01")).unwrap();

    // Add canonical .split1 -> succeeds immediately with zero manual cleanup!
    std::fs::write(in_dir.join("game.bundle.split1"), p1).unwrap();
    let mut mgr_ok = AssetsManager::new();
    mgr_ok.load_files_and_folders(&[in_dir.clone()]).unwrap();
    assert_eq!(mgr_ok.assets_file_list.len(), 1);
    assert!(!in_dir.join("game.bundle").exists());

    // Memory path produces identical result
    let mut mgr_mem = AssetsManager::new();
    mgr_mem
        .load_from_memory_files(vec![
            ("game.bundle.split0".into(), p0.to_vec()),
            ("game.bundle.split1".into(), p1.to_vec()),
            ("game.bundle.split2".into(), p2.to_vec()),
        ])
        .unwrap();
    assert_eq!(mgr_mem.assets_file_list.len(), 1);

    // ZIP path with split parts works identically
    let mut zip_buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("game.bundle.split0", opts).unwrap();
        zw.write_all(p0).unwrap();
        zw.start_file("game.bundle.split1", opts).unwrap();
        zw.write_all(p1).unwrap();
        zw.start_file("game.bundle.split2", opts).unwrap();
        zw.write_all(p2).unwrap();
        zw.finish().unwrap();
    }
    let mut mgr_zip = AssetsManager::new();
    mgr_zip.load_from_memory("pack.zip".into(), zip_buf).unwrap();
    assert_eq!(mgr_zip.assets_file_list.len(), 1);
}

// =========================================================================
// Item 04: decompress_to_disk temp files cleaned up cleanly via TempPath
// =========================================================================

#[test]
fn item_04_decompress_to_disk_temp_file_lifecycle() {
    let sf = build_hero_scene_sf();
    let bundle = build_unityfs_bundle_multi(&[("CAB-disk", &sf), ("CAB-disk.resS", b"RES_PAYLOAD")]);
    let tmp = tempfile::tempdir().unwrap();
    let cache_dir = tmp.path().join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let bundle_path = tmp.path().join("disk.bundle");
    std::fs::write(&bundle_path, &bundle).unwrap();

    let mut session = StudioSession::new();
    session.manager.options.decompress_to_disk = true;
    session.manager.options.custom_cache_path = Some(cache_dir.clone());
    session.load_paths(&[bundle_path]).unwrap();

    let count_cache_files = || {
        std::fs::read_dir(&cache_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .count()
    };
    assert_eq!(count_cache_files(), 1, "expected 1 active temp cache file");

    // Hold a cloned ByteSource slice across clear() -> stays readable, then deletes on drop!
    let cloned_res = session.manager.resource_registry.get("CAB-disk.resS").unwrap();
    session.clear();
    assert_eq!(cloned_res.read_all().unwrap(), b"RES_PAYLOAD");
    drop(cloned_res);
    assert_eq!(
        count_cache_files(),
        0,
        "temp cache file must be removed once last ByteSource drops"
    );
}

// =========================================================================
// Item 05: ParseFailed diagnostics, Convert fails cleanly, ZIP propagates Unsupported
// =========================================================================

#[test]
fn item_05_parse_failed_and_zip_unsupported_propagation() {
    let valid_tex = build_texture2d_blob("GoodTex", 2, 2, &[255u8; 16], None);
    let truncated_tex = vec![0u8; 16]; // valid header? no, truncated Texture2D
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (1, ClassIDType::Texture2D as i32, valid_tex),
            (2, ClassIDType::Texture2D as i32, truncated_tex),
        ],
        &[],
    );

    let mut session = StudioSession::new();
    session.load_from_memory("broken.assets".into(), sf).unwrap();

    let bad_key = ObjectKey { file_index: 0, path_id: 2 };
    assert!(matches!(
        session.manager.objects[&bad_key].parsed,
        ParsedObject::ParseFailed { .. }
    ));
    let logs = session.take_logs();
    assert!(
        logs.iter().any(|l| l.message.contains("PathID=2")),
        "expected structured parse diagnostic in logs: {logs:?}"
    );

    let ids: Vec<usize> = (0..session.assets.len()).collect();
    let tmp = tempfile::tempdir().unwrap();
    let sum = session
        .export_by_ids(&ids, &tmp.path().join("convert"), ExportMode::Convert)
        .unwrap();
    assert_eq!(sum.exported, 1);
    assert_eq!(sum.failed, 1);

    // Raw mode still succeeds for the truncated object
    let bad_asset_id = session.assets.iter().find(|a| a.path_id == 2).unwrap().id;
    let raw_sum = session
        .export_by_ids(&[bad_asset_id], &tmp.path().join("raw"), ExportMode::Raw)
        .unwrap();
    assert_eq!(raw_sum.exported, 1);
    assert_eq!(raw_sum.failed, 0);

    // Stripped version inside ZIP must propagate Unsupported error (same as direct load)
    let stripped_sf = build_serialized_file_v22("0.0.0", &[(1, ClassIDType::TextAsset as i32, build_text_asset_blob("x", b"y"))], &[]);
    let mut zip_buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
        zw.start_file("stripped.assets", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&stripped_sf).unwrap();
        zw.finish().unwrap();
    }
    let mut mgr = AssetsManager::new();
    let err = mgr.load_from_memory("stripped.zip".into(), zip_buf).unwrap_err();
    assert!(
        matches!(err, AssetStudioError::Unsupported(_)),
        "expected Unsupported error from ZIP, got {err:?}"
    );
}

// =========================================================================
// Item 06: Duplicate basenames & scope-aware .resS resolution
// =========================================================================

#[test]
fn item_06_duplicate_basenames_and_scoped_ress_resolution() {
    let red = solid_rgba(255, 0, 0, 255);
    let green = solid_rgba(0, 255, 0, 255);

    let sf_a = build_serialized_file_v22(
        "2022.3.20f1",
        &[(3, ClassIDType::Texture2D as i32, build_texture2d_blob("TexA", 4, 4, &[], Some(("shared.resS", 0, 64))))],
        &[],
    );
    let sf_b = build_serialized_file_v22(
        "2022.3.20f1",
        &[(3, ClassIDType::Texture2D as i32, build_texture2d_blob("TexB", 4, 4, &[], Some(("shared.resS", 0, 64))))],
        &[],
    );

    let tmp = tempfile::tempdir().unwrap();
    let dir_a = tmp.path().join("A");
    let dir_b = tmp.path().join("B");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    std::fs::write(dir_a.join("shared.assets"), &sf_a).unwrap();
    std::fs::write(dir_a.join("shared.resS"), &red).unwrap();
    std::fs::write(dir_b.join("shared.assets"), &sf_b).unwrap();
    std::fs::write(dir_b.join("shared.resS"), &green).unwrap();

    for order in [vec![dir_a.clone(), dir_b.clone()], vec![dir_b.clone(), dir_a.clone()]] {
        let mut session = StudioSession::new();
        let ov = session.load_paths(&order).unwrap();
        assert_eq!(ov.file_count, 2, "both identically named shared.assets files must load");

        let mut colors_by_name = HashMap::new();
        for item in &session.assets {
            if item.type_string == "Texture2D" {
                let key = ObjectKey {
                    file_index: item.file_index,
                    path_id: item.path_id,
                };
                let ParsedObject::Texture2D(tex) = &session.manager.objects[&key].parsed else {
                    panic!("expected Texture2D");
                };
                let decoded = assetstudio_export::texture::decode_texture2d(tex, false).unwrap();
                let px = decoded.get_pixel(0, 0).0;
                colors_by_name.insert(item.name.clone(), [px[0], px[1], px[2]]);
            }
        }
        assert_eq!(colors_by_name.get("TexA"), Some(&[255, 0, 0]));
        assert_eq!(colors_by_name.get("TexB"), Some(&[0, 255, 0]));
    }
}

// =========================================================================
// Item 07: AssetBundle preloadTable propagation & SceneHierarchy mesh grouping
// =========================================================================

#[test]
fn item_07_preload_table_and_scene_hierarchy_mesh_grouping() {
    let blobs = vec![
        (3, ClassIDType::Texture2D as i32, build_texture2d_blob("PreloadTex", 4, 4, &solid_rgba(10, 20, 30, 255), None)),
        (5, ClassIDType::Mesh as i32, build_mesh_blob("SharedTri")),
        (6, ClassIDType::Material as i32, build_material_blob("Mat", 3)),
        (10, ClassIDType::GameObject as i32, build_game_object_blob("HeroRoot", &[11, 12, 13])),
        (11, ClassIDType::Transform as i32, build_transform_blob(10, [0.0, 0.0, 0.0], &[], 0)),
        (12, ClassIDType::MeshFilter as i32, build_mesh_filter_blob(10, 5)),
        (13, ClassIDType::MeshRenderer as i32, build_mesh_renderer_blob(10, 6)),
        // Second GameObject sharing the exact same Mesh #5
        (20, ClassIDType::GameObject as i32, build_game_object_blob("HeroClone", &[21, 22])),
        (21, ClassIDType::Transform as i32, build_transform_blob(20, [5.0, 0.0, 0.0], &[], 0)),
        (22, ClassIDType::MeshFilter as i32, build_mesh_filter_blob(20, 5)),
        (
            30,
            ClassIDType::AssetBundle as i32,
            build_asset_bundle_blob(
                "bundle",
                &[10, 5, 3],
                &[("assets/prefabs/hero.prefab", 0, 3, 10)],
            ),
        ),
    ];
    let sf = build_serialized_file_v22("2022.3.20f1", &blobs, &[]);
    let mut session = StudioSession::new();
    session.load_from_memory("preload.assets".into(), sf).unwrap();

    // Mesh #5 and Texture2D #3 must inherit container path via preloadTable
    let tex_item = session.assets.iter().find(|a| a.path_id == 3).unwrap();
    let mesh_item = session.assets.iter().find(|a| a.path_id == 5).unwrap();
    assert_eq!(tex_item.container, "assets/prefabs/hero.prefab");
    assert_eq!(mesh_item.container, "assets/prefabs/hero.prefab");

    // Shared Mesh #5 belongs to BOTH HeroRoot and HeroClone in object_scene_nodes
    let mesh_key = ObjectKey { file_index: 0, path_id: 5 };
    let scene_owners = session.object_scene_nodes.get(&mesh_key).unwrap();
    assert_eq!(scene_owners.len(), 2);

    // Export Mesh #5 grouped by SceneHierarchy -> nested under HeroRoot (NOT root!)
    session.export_options.asset_group_option = AssetGroupOption::SceneHierarchy;
    let (_, mem_files) = session
        .export_by_ids_to_memory(&[mesh_item.id], ExportMode::Convert)
        .unwrap();
    let mesh_rel = mem_files.keys().next().unwrap();
    assert!(
        mesh_rel.contains("HeroRoot") && mesh_rel.ends_with("SharedTri.obj"),
        "expected SceneHierarchy path containing HeroRoot/SharedTri.obj, got {mesh_rel}"
    );
}

// =========================================================================
// Item 08: Master SpriteAtlas always beats variant regardless of load order
// =========================================================================

#[test]
fn item_08_sprite_atlas_master_beats_variant_deterministically() {
    let guid = [7u8; 16];
    let rd_id = 99i64;
    let red_tex = build_texture2d_blob("VariantTex", 4, 4, &solid_rgba(255, 0, 0, 255), None);
    let green_tex = build_texture2d_blob("MasterTex", 4, 4, &solid_rgba(0, 255, 0, 255), None);
    // Sprite's direct m_SpriteAtlas points to VARIANT atlas (21), while MASTER atlas (22) also packs it!
    let sprite = build_sprite_blob("HeroSprite", guid, rd_id, 21, 0);
    let variant_atlas = build_sprite_atlas_blob("Atlas_Variant", 4, guid, rd_id, 1, true);
    let master_atlas = build_sprite_atlas_blob("Atlas_Master", 4, guid, rd_id, 2, false);

    for master_first in [false, true] {
        let mut blobs = vec![
            (1, ClassIDType::Texture2D as i32, red_tex.clone()),
            (2, ClassIDType::Texture2D as i32, green_tex.clone()),
            (4, ClassIDType::Sprite as i32, sprite.clone()),
        ];
        if master_first {
            blobs.push((22, ClassIDType::SpriteAtlas as i32, master_atlas.clone()));
            blobs.push((21, ClassIDType::SpriteAtlas as i32, variant_atlas.clone()));
        } else {
            blobs.push((21, ClassIDType::SpriteAtlas as i32, variant_atlas.clone()));
            blobs.push((22, ClassIDType::SpriteAtlas as i32, master_atlas.clone()));
        }

        let sf = build_serialized_file_v22("2022.3.20f1", &blobs, &[]);
        let mut mgr = AssetsManager::new();
        mgr.load_from_memory("atlas.assets".into(), sf).unwrap();

        let sp_key = ObjectKey { file_index: 0, path_id: 4 };
        let ParsedObject::Sprite(sp) = &mgr.objects[&sp_key].parsed else {
            panic!("expected Sprite");
        };
        let info = get_sprite_info(&mgr, sp_key, sp, true).unwrap();
        assert_eq!(info.parent_texture_key, Some(ObjectKey { file_index: 0, path_id: 2 }));

        let rendered = render_sprite(&mgr, sp_key, sp, true, SpriteMaskMode::Off).unwrap();
        // Green master texture pixels (not red variant pixels!)
        let px = rendered.get_pixel(0, 0).0;
        assert_eq!((px[0], px[1], px[2]), (0, 255, 0));

        let hash = compute_sprite_hash(&mgr, sp_key, sp, true, SpriteMaskMode::Off);
        assert!(hash.is_ok());
    }
}

// =========================================================================
// Item 09: .asmo Mod PascalCase compatibility & validation
// =========================================================================

fn wrap_asmo_container(json_bytes: &[u8]) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(json_bytes);
    let crc = crc32fast::hash(json_bytes);
    let mut out = Vec::with_capacity(16 + b64.len());
    out.extend_from_slice(b"ASMO");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&(b64.len() as i32).to_be_bytes());
    out.extend_from_slice(b64.as_bytes());
    out
}

#[test]
fn item_09_asmo_mod_pascalcase_compatibility_and_validation() {
    let mut opts = GameSpecificOptions::default();
    opts.custom_unity_version = Some(UnityVersion::parse("2022.3.20f1").unwrap());
    opts.bundles.custom_block_info_compression = CompressionType::Lz4;
    opts.bundles.custom_block_compression = CompressionType::Lzham;
    opts.meshes.tuanjie_mesh_parsing_mode = TuanjieMeshParsingMode::Tuanjie;

    let bytes = opts.to_asmo_bytes().unwrap();
    assert_eq!(&bytes[0..4], b"ASMO");
    let json_bytes = base64::engine::general_purpose::STANDARD
        .decode(&bytes[16..])
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&json_bytes).unwrap();
    assert_eq!(v["CustomUnityVersion"]["Major"], 2022);
    assert_eq!(v["CustomUnityVersion"]["Minor"], 3);
    assert_eq!(v["CustomUnityVersion"]["Patch"], 20);
    assert_eq!(v["CustomUnityVersion"]["FullVersion"], "2022.3.20f1");
    assert_eq!(v["Bundles"]["CustomBlockInfoCompression"], 2);
    assert_eq!(v["Bundles"]["CustomBlockCompression"], 4);
    assert_eq!(v["Meshes"]["TuanjieMeshParsingMode"], 1);

    let rt = GameSpecificOptions::load_asmo_bytes(&bytes).unwrap();
    assert_eq!(rt.custom_unity_version.unwrap().full_version, "2022.3.20f1");
    assert_eq!(rt.bundles.custom_block_info_compression, CompressionType::Lz4);
    assert_eq!(rt.bundles.custom_block_compression, CompressionType::Lzham);
    assert_eq!(rt.meshes.tuanjie_mesh_parsing_mode, TuanjieMeshParsingMode::Tuanjie);

    // Mod ReferenceHandler.Preserve JSON ($id + Major/Minor/Patch without FullVersion)
    let mod_json = wrap_asmo_container(
        br#"{
        "$id": "1",
        "CustomUnityVersion": { "$id": "2", "Major": 2021, "Minor": 3, "Patch": 15 },
        "Bundles": { "$id": "3", "CustomBlockInfoCompression": -1, "CustomBlockCompression": 5 },
        "Meshes": { "$id": "4", "TuanjieMeshParsingMode": 2 }
    }"#,
    );
    let parsed_mod = GameSpecificOptions::load_asmo_bytes(&mod_json).unwrap();
    assert_eq!(parsed_mod.custom_unity_version.unwrap().full_version, "2021.3.15f1");
    assert_eq!(parsed_mod.bundles.custom_block_info_compression, CompressionType::Auto);
    assert_eq!(parsed_mod.bundles.custom_block_compression, CompressionType::Zstd);
    assert_eq!(parsed_mod.meshes.tuanjie_mesh_parsing_mode, TuanjieMeshParsingMode::Unity);

    // Legacy snake_case JSON still accepted
    let legacy = wrap_asmo_container(
        br#"{
        "custom_unity_version": "2020.3.48f1",
        "bundles": { "custom_block_compression": "Oodle" }
    }"#,
    );
    let parsed_legacy = GameSpecificOptions::load_asmo_bytes(&legacy).unwrap();
    assert_eq!(parsed_legacy.custom_unity_version.unwrap().full_version, "2020.3.48f1");
    assert_eq!(parsed_legacy.bundles.custom_block_compression, CompressionType::Oodle);

    // Empty / unrelated JSON must be rejected!
    assert!(GameSpecificOptions::load_asmo_bytes(&wrap_asmo_container(b"{}")).is_err());
    assert!(
        GameSpecificOptions::load_asmo_bytes(&wrap_asmo_container(br#"{"foo": "bar"}"#)).is_err()
    );
}

// =========================================================================
// Item 10: FBX duplicate names & ancestor Transform chain reconstruction
// =========================================================================

#[test]
fn item_10_fbx_duplicate_names_and_ancestor_transform_chain() {
    let blobs = vec![
        (3, ClassIDType::Texture2D as i32, build_texture2d_blob("SharedTex", 4, 4, &solid_rgba(120, 60, 200, 255), None)),
        (5, ClassIDType::Mesh as i32, build_mesh_blob("SharedMesh")),
        (6, ClassIDType::Material as i32, build_material_blob("SharedMat", 3)),
        (7, ClassIDType::Material as i32, build_material_blob("SharedMat", 3)),
        // Subtree 1: Ancestor (7, 0, 0) -> HeroRoot (1, 2, 3)
        (100, ClassIDType::GameObject as i32, build_game_object_blob("Ancestor", &[101])),
        (101, ClassIDType::Transform as i32, build_transform_blob(100, [7.0, 0.0, 0.0], &[11], 0)),
        (10, ClassIDType::GameObject as i32, build_game_object_blob("HeroRoot", &[11, 12, 13])),
        (11, ClassIDType::Transform as i32, build_transform_blob(10, [1.0, 2.0, 3.0], &[], 101)),
        (12, ClassIDType::MeshFilter as i32, build_mesh_filter_blob(10, 5)),
        (13, ClassIDType::MeshRenderer as i32, build_mesh_renderer_blob(10, 6)),
        // Subtree 2: duplicate name HeroRoot with duplicate material name SharedMat
        (20, ClassIDType::GameObject as i32, build_game_object_blob("HeroRoot", &[21, 22, 23])),
        (21, ClassIDType::Transform as i32, build_transform_blob(20, [9.0, 0.0, 0.0], &[], 0)),
        (22, ClassIDType::MeshFilter as i32, build_mesh_filter_blob(20, 5)),
        (23, ClassIDType::MeshRenderer as i32, build_mesh_renderer_blob(20, 7)),
    ];
    let sf = build_serialized_file_v22("2022.3.20f1", &blobs, &[]);
    let mut session = StudioSession::new();
    session.load_from_memory("dup_scene.assets".into(), sf).unwrap();
    session.export_options.fbx_settings.fbx_format = 1; // ASCII for easy inspection

    // 1. Export ONLY child HeroRoot (path_id 10) -> MUST reconstruct Ancestor parent with (7, 0, 0)!
    let child_node = session
        .scene_nodes
        .iter()
        .find(|n| n.game_object_path_id == Some(10))
        .unwrap()
        .id;
    let (_, child_files) = session
        .export_scene_objects_split_to_memory(&[child_node], &[], false)
        .unwrap();
    let fbx_child = String::from_utf8(
        child_files
            .iter()
            .find(|(k, _)| k.ends_with(".fbx"))
            .unwrap()
            .1
            .clone(),
    )
    .unwrap();
    assert!(
        fbx_child.contains("Model::Ancestor"),
        "expected reconstructed Ancestor transform in child FBX"
    );

    // 2. Merge BOTH identically named HeroRoot subtrees -> distinct Model IDs each with their own Geometry & Material connection!
    let other_node = session
        .scene_nodes
        .iter()
        .find(|n| n.game_object_path_id == Some(20))
        .unwrap()
        .id;
    let merged_files = session
        .export_scene_objects_merge_to_memory(&[child_node, other_node], &[], "merged.fbx", false)
        .unwrap();
    let fbx_merged = String::from_utf8(merged_files["merged.fbx"].clone()).unwrap();
    let hero_model_ids: Vec<&str> = fbx_merged
        .lines()
        .filter(|l| l.contains("Model: ") && l.contains("\"Model::HeroRoot\""))
        .map(|l| l.split("Model: ").nth(1).unwrap().split(',').next().unwrap().trim())
        .collect();
    assert_eq!(hero_model_ids.len(), 2, "expected 2 distinct Model::HeroRoot IDs");
    assert_ne!(hero_model_ids[0], hero_model_ids[1]);

    // Verify EACH HeroRoot Model ID receives its own distinct Geometry OO connection
    let geom_ids: Vec<&str> = fbx_merged
        .lines()
        .filter(|l| l.contains("Geometry: ") && l.contains("\"Geometry::"))
        .map(|l| l.split("Geometry: ").nth(1).unwrap().split(',').next().unwrap().trim())
        .collect();
    assert_eq!(geom_ids.len(), 2, "expected 2 distinct Geometry nodes");
    let mut matched_models = std::collections::HashSet::new();
    for gid in &geom_ids {
        for mid in &hero_model_ids {
            if fbx_merged.contains(&format!("C: \"OO\", {gid}, {mid}")) {
                matched_models.insert(*mid);
            }
        }
    }
    assert_eq!(
        matched_models.len(),
        2,
        "each HeroRoot Model ID must be connected to its own Geometry node"
    );
}

// =========================================================================
// Item 11: Full glTF 2.0 (.glb) hierarchy, transforms, materials, textures, skins, morphs, animations
// =========================================================================

fn parse_glb(bytes: &[u8]) -> (serde_json::Value, Vec<u8>) {
    assert!(bytes.len() >= 20 && &bytes[0..4] == b"glTF");
    let ver = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(ver, 2);
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    assert_eq!(&bytes[16..20], b"JSON");
    let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    let bin_off = 20 + json_len;
    let bin_len = u32::from_le_bytes(bytes[bin_off..bin_off + 4].try_into().unwrap()) as usize;
    assert_eq!(&bytes[bin_off + 4..bin_off + 8], b"BIN\0");
    let bin = bytes[bin_off + 8..bin_off + 8 + bin_len].to_vec();
    (json, bin)
}

#[test]
fn item_11_glb_full_scene_materials_textures_skins_morphs_animations() {
    // Build a synthetic ImportedModel exercising every glTF 2.0 feature
    let rgba_img = image::RgbaImage::from_raw(4, 4, solid_rgba(200, 100, 50, 255)).unwrap();
    let png_bytes = assetstudio_export::texture::encode_image(&rgba_img, ImageFormat::Png).unwrap();

    let bone_mat = Matrix4x4::from_slice([
        1.0, 0.0, 0.0, 1.0,
        0.0, 1.0, 0.0, 2.0,
        0.0, 0.0, 1.0, 3.0,
        0.0, 0.0, 0.0, 1.0,
    ]);

    let mut has_uv = [false; 8];
    has_uv[0] = true;
    has_uv[1] = true;

    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 0,
            name: "Root".into(),
            path: "Root".into(),
            transform_key: None,
            local_position: Vector3::new(5.0, 6.0, 7.0),
            local_rotation: Quaternion::new(0.0, 0.0, 0.0, 1.0),
            local_scale: Vector3::new(1.0, 1.0, 1.0),
            children: vec![ImportedFrame {
                node_id: 1,
                name: "Bone0".into(),
                path: "Root/Bone0".into(),
                transform_key: None,
                local_position: Vector3::new(0.0, 1.0, 0.0),
                local_rotation: Quaternion::new(0.0, 0.0, 0.0, 1.0),
                local_scale: Vector3::new(1.0, 1.0, 1.0),
                children: vec![],
            }],
        },
        meshes: vec![ImportedMesh {
            path: "Root".into(),
            node_id: 0,
            vertices: vec![
                ImportedVertex {
                    position: Vector3::new(0.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::new(1.0, 0.0, 0.0, 1.0),
                    uvs: vec![Vector2::new(0.0, 0.0), Vector2::new(0.5, 0.5)],
                    color: Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 },
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                ImportedVertex {
                    position: Vector3::new(1.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::new(1.0, 0.0, 0.0, 1.0),
                    uvs: vec![Vector2::new(1.0, 0.0), Vector2::new(1.0, 0.5)],
                    color: Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 },
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                ImportedVertex {
                    position: Vector3::new(0.0, 1.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::new(1.0, 0.0, 0.0, 1.0),
                    uvs: vec![Vector2::new(0.0, 1.0), Vector2::new(0.5, 1.0)],
                    color: Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 },
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
            ],
            has_normal: true,
            has_tangent: true,
            has_color: true,
            has_uv,
            submeshes: vec![ImportedSubmesh {
                indices: vec![0, 1, 2],
                material_name: Some("Mat0".into()),
                material_index: Some(0),
            }],
            bones: vec![ImportedBone {
                path: "Root/Bone0".into(),
                node_id: Some(1),
                matrix: bone_mat,
            }],
            morphs: vec![ImportedMorphChannel {
                name: "Smile".into(),
                keyframes: vec![ImportedMorphKeyframe {
                    weight: 100.0,
                    has_normals: false,
                    vertices: vec![ImportedMorphVertex {
                        index: 2,
                        position: Vector3::new(0.0, 0.25, 0.0),
                        normal: Vector3::new(0.0, 0.0, 0.0),
                    }],
                }],
            }],
        }],
        materials: vec![ImportedMaterial {
            name: "Mat0".into(),
            object_key: ObjectKey { file_index: 0, path_id: 1 },
            diffuse: Color { r: 0.8, g: 0.4, b: 0.2, a: 1.0 },
            ambient: Color::default(),
            specular: Color::default(),
            emissive: Color { r: 0.1, g: 0.2, b: 0.3, a: 1.0 },
            reflection: Color::default(),
            shininess: 32.0,
            transparency: 0.0,
            textures: vec![ImportedMaterialTexture {
                name: "albedo.png".into(),
                texture_index: 0,
                dest: 0,
                offset: Vector2::new(0.0, 0.0),
                scale: Vector2::new(1.0, 1.0),
            }],
        }],
        textures: vec![ImportedTexture {
            name: "albedo.png".into(),
            data: png_bytes,
            mime_type: "image/png".into(),
        }],
        animations: vec![ImportedAnimation {
            name: "Wave".into(),
            sample_rate: 30.0,
            tracks: vec![ImportedAnimationTrack {
                path: "Root/Bone0".into(),
                node_id: Some(1),
                translations: vec![
                    AnimKeyVec3 { time: 0.0, value: Vector3::new(0.0, 1.0, 0.0) },
                    AnimKeyVec3 { time: 1.0, value: Vector3::new(0.0, 2.0, 0.0) },
                ],
                rotations: vec![],
                scalings: vec![],
                blend_shapes: HashMap::new(),
            }],
        }],
    };

    let sink = MemorySink::new();
    export_glb_with_sink_opts(&model, Path::new("full.glb"), Path::new(""), &sink).unwrap();
    let files = sink.into_files();
    let (json, bin) = parse_glb(&files["full.glb"]);

    // Verify hierarchy & root translation
    let nodes = json["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["name"], "Root");
    assert_eq!(nodes[0]["children"].as_array().unwrap()[0], 1);
    assert_eq!(nodes[0]["translation"][0].as_f64().unwrap(), 5.0);

    // Verify material & embedded PNG image
    assert_eq!(json["materials"].as_array().unwrap().len(), 1);
    assert_eq!(json["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["index"], 0);
    assert_eq!(json["images"][0]["mimeType"], "image/png");
    let img_bv = json["images"][0]["bufferView"].as_u64().unwrap() as usize;
    let bv = &json["bufferViews"][img_bv];
    let img_off = bv["byteOffset"].as_u64().unwrap() as usize;
    let img_len = bv["byteLength"].as_u64().unwrap() as usize;
    assert!(bin[img_off..img_off + img_len].starts_with(b"\x89PNG"));

    // Verify multi-UV, vertex colors, morph targets, skins (column-major inverseBindMatrices), and animation
    let prim = &json["meshes"][0]["primitives"][0];
    assert!(prim["attributes"]["TEXCOORD_0"].is_number());
    assert!(prim["attributes"]["TEXCOORD_1"].is_number());
    assert!(prim["attributes"]["COLOR_0"].is_number());
    assert_eq!(prim["targets"].as_array().unwrap().len(), 1);
    assert_eq!(json["skins"].as_array().unwrap().len(), 1);
    assert_eq!(json["animations"].as_array().unwrap().len(), 1);

    // Check inverseBindMatrices column-major layout (translation at elements 12, 13, 14!)
    let ibm_acc = json["skins"][0]["inverseBindMatrices"].as_u64().unwrap() as usize;
    let ibm_bv = json["accessors"][ibm_acc]["bufferView"].as_u64().unwrap() as usize;
    let ibm_off = json["bufferViews"][ibm_bv]["byteOffset"].as_u64().unwrap() as usize;
    let mut ibm_f32 = [0f32; 16];
    for i in 0..16 {
        ibm_f32[i] = f32::from_le_bytes(bin[ibm_off + i * 4..ibm_off + (i + 1) * 4].try_into().unwrap());
    }
    assert!((ibm_f32[12] - 1.0).abs() < 1e-5);
    assert!((ibm_f32[13] - 2.0).abs() < 1e-5);
    assert!((ibm_f32[14] - 3.0).abs() < 1e-5);
}

// =========================================================================
// Item 12: Live2D boundary matching, CubismFadeMotionData, ConstantClip & force_bezier
// =========================================================================

fn build_minimal_moc3_bytes() -> Vec<u8> {
    // Minimal valid MOC3 v3 binary header matching `try_parse_cubism_moc`
    let mut buf = vec![0u8; 512];
    buf[0..4].copy_from_slice(b"MOC3");
    buf[4] = 3; // version 3
    buf[5] = 0; // little-endian
    // Header offsets:
    // 64: count_info_off = 128
    // 68: canvas_info_off = 192
    // 76: part_ids_off = 320
    // 264: param_ids_off = 384
    buf[64..68].copy_from_slice(&128u32.to_le_bytes());
    buf[68..72].copy_from_slice(&192u32.to_le_bytes());
    buf[76..80].copy_from_slice(&320u32.to_le_bytes());
    buf[264..268].copy_from_slice(&384u32.to_le_bytes());
    // CountInfo at 128: parts=1 (+0), ..., params=1 (+20)
    buf[128..132].copy_from_slice(&1u32.to_le_bytes());
    buf[148..152].copy_from_slice(&1u32.to_le_bytes());
    // CanvasInfo at 192: ppu=100, cx=0.5, cy=0.5, w=1000, h=1000
    buf[192..196].copy_from_slice(&100.0f32.to_le_bytes());
    buf[196..200].copy_from_slice(&0.5f32.to_le_bytes());
    buf[200..204].copy_from_slice(&0.5f32.to_le_bytes());
    buf[204..208].copy_from_slice(&1000.0f32.to_le_bytes());
    buf[208..212].copy_from_slice(&1000.0f32.to_le_bytes());
    // Fixed 64-byte Part ID at 320, Parameter ID at 384
    buf[320..325].copy_from_slice(b"PartA");
    buf[384..395].copy_from_slice(b"ParamAngleX");
    buf
}

fn build_cubism_moc_mono_blob(name: &str, moc_bytes: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    write_pptr_v5(&mut b, 0, 0); // gameObject
    b.push(1); // enabled
    align4(&mut b);
    write_pptr_v5(&mut b, 0, 0); // script
    write_aligned_string(&mut b, name);
    b.extend_from_slice(&(moc_bytes.len() as i32).to_le_bytes());
    b.extend_from_slice(moc_bytes);
    align4(&mut b);
    b
}

fn build_mono_script_blob(class_name: &str) -> Vec<u8> {
    let mut b = Vec::new();
    write_aligned_string(&mut b, class_name); // m_Name
    b.extend_from_slice(&0i32.to_le_bytes()); // m_ExecutionOrder
    b.extend_from_slice(&[0u8; 16]); // m_PropertiesHash (v5+)
    write_aligned_string(&mut b, class_name); // m_ClassName
    write_aligned_string(&mut b, "Live2D.Cubism.Framework.MotionFade"); // m_Namespace
    write_aligned_string(&mut b, "Live2D.Cubism.dll"); // m_AssemblyName
    b
}

fn build_cubism_fade_motion_mono_blob(
    name: &str,
    script_pid: i64,
    motion_name: &str,
    param_id: &str,
) -> Vec<u8> {
    let mut b = Vec::new();
    write_pptr_v5(&mut b, 0, 0); // gameObject
    b.push(1); // enabled
    align4(&mut b);
    write_pptr_v5(&mut b, 0, script_pid); // script -> MonoScript(CubismFadeMotionData)
    write_aligned_string(&mut b, name);
    // CubismFadeMotionData binary layout (matching Live2D Cubism SDK):
    write_aligned_string(&mut b, motion_name);
    b.extend_from_slice(&0.5f32.to_le_bytes()); // FadeInTime
    b.extend_from_slice(&0.5f32.to_le_bytes()); // FadeOutTime
    // ParameterIds (1)
    b.extend_from_slice(&1i32.to_le_bytes());
    write_aligned_string(&mut b, param_id);
    // ParameterCurves (1 AnimationCurve with 2 keyframes)
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&2i32.to_le_bytes()); // 2 keyframes
    // kf 0: time=0, value=0, inSlope=0, outSlope=1, weightedMode=0, inWeight=0, outWeight=0
    for f in [0.0f32, 0.0, 0.0, 1.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    for f in [0.0f32, 0.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    // kf 1: time=1, value=10, inSlope=1, outSlope=0, weightedMode=0, inWeight=0, outWeight=0
    for f in [1.0f32, 10.0, 1.0, 0.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&0i32.to_le_bytes());
    for f in [0.0f32, 0.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&2i32.to_le_bytes()); // preInfinity
    b.extend_from_slice(&2i32.to_le_bytes()); // postInfinity
    b.extend_from_slice(&4i32.to_le_bytes()); // rotationOrder
    // ParameterFadeInTimes (1), ParameterFadeOutTimes (1), MotionLength
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&(-1.0f32).to_le_bytes());
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&(-1.0f32).to_le_bytes());
    b.extend_from_slice(&1.0f32.to_le_bytes()); // MotionLength
    b
}

#[test]
fn item_12_live2d_boundary_fade_motion_constant_clip_and_force_bezier() {
    let moc_bytes = build_minimal_moc3_bytes();
    let blobs = vec![
        (100, ClassIDType::MonoScript as i32, build_mono_script_blob("CubismFadeMotionData")),
        (1, ClassIDType::MonoBehaviour as i32, build_cubism_moc_mono_blob("hero.moc3", &moc_bytes)),
        (2, ClassIDType::Texture2D as i32, build_texture2d_blob("texture_00", 4, 4, &solid_rgba(255, 0, 0, 255), None)),
        // Sibling directory "hero2" texture must NEVER leak into "hero" model!
        (3, ClassIDType::Texture2D as i32, build_texture2d_blob("texture_hero2", 4, 4, &solid_rgba(0, 255, 0, 255), None)),
        (4, ClassIDType::MonoBehaviour as i32, build_cubism_fade_motion_mono_blob("idle.fade", 100, "idle_fade", "ParamAngleX")),
        (
            5,
            ClassIDType::AssetBundle as i32,
            build_asset_bundle_blob(
                "l2d",
                &[],
                &[
                    ("assets/live2d/hero/hero.moc3.asset", 0, 0, 1),
                    ("assets/live2d/hero/textures/texture_00.png", 0, 0, 2),
                    ("assets/live2d/hero2/textures/texture_hero2.png", 0, 0, 3),
                    ("assets/live2d/hero/motions/idle.fade.asset", 0, 0, 4),
                ],
            ),
        ),
    ];
    let sf = build_serialized_file_v22("2022.3.20f1", &blobs, &[]);
    let mut session = StudioSession::new();
    session.load_from_memory("l2d.assets".into(), sf).unwrap();

    // 1. MonoBehaviour (CubismFadeMotionData) mode + boundary check + force_bezier=false vs true
    session.export_options.live2d_options = Live2DOptions {
        motion_mode: Live2DMotionMode::MonoBehaviour,
        force_bezier: true,
        filter_textures: false,
        ..Live2DOptions::default()
    };
    let (sum_fade, files_fade) = session.export_live2d_to_memory(None, None).unwrap();
    assert_eq!(sum_fade.exported, 1);
    assert!(
        !files_fade.keys().any(|k| k.contains("texture_hero2")),
        "sibling directory hero2 must NEVER contaminate hero model: {:?}",
        files_fade.keys().collect::<Vec<_>>()
    );
    let motion_entry = files_fade
        .iter()
        .find(|(k, _)| k.ends_with(".motion3.json"))
        .expect("expected .motion3.json from CubismFadeMotionData");
    let motion_json: serde_json::Value = serde_json::from_slice(motion_entry.1).unwrap();
    let segs = motion_json["Curves"][0]["Segments"].as_array().unwrap();
    // force_bezier=true emits Bezier segment type 1 (t0, v0, 1, c1x, c1y, c2x, c2y, t1, v1) -> len 9
    assert_eq!(segs[2].as_f64(), Some(1.0));

    // 2. ConstantClip-only AnimationClip must not be omitted!
    let mut const_clip = AnimationClip::default();
    const_clip.name = "const_only".into();
    const_clip.sample_rate = 30.0;
    const_clip.muscle_clip.stop_time = 1.0;
    const_clip.muscle_clip.clip.streamed_clip = StreamedClip::default();
    const_clip.muscle_clip.clip.constant_clip = ConstantClip { data: vec![0.42] };
    const_clip.clip_binding_constant.generic_bindings.push(GenericBinding {
        path: crc32fast::hash(b"Parameters/ParamAngleX"),
        attribute: 0,
        script: Default::default(),
        type_id: ClassIDType::MonoBehaviour as i32,
        custom_type: 0,
        is_pptr_curve: 0,
    });
    // Inject synthetic AnimationClip directly into manager for unit test
    let clip_key = ObjectKey { file_index: 0, path_id: 999 };
    session.manager.objects.insert(
        clip_key,
        assetstudio_core::manager::LoadedObject {
            key: clip_key,
            info: assetstudio_core::serialized::ObjectInfo {
                byte_start: 0,
                byte_size: 16,
                type_id: ClassIDType::AnimationClip as i32,
                class_id: ClassIDType::AnimationClip as i32,
                is_destroyed: 0,
                stripped: 0,
                path_id: 999,
                serialized_type_index: None,
            },
            class_type: ClassIDType::AnimationClip,
            parsed: ParsedObject::AnimationClip(const_clip),
        },
    );
    session.manager.object_order.push(clip_key);
    let moc_key = ObjectKey { file_index: 0, path_id: 1 };
    let sink = MemorySink::new();
    let opts_v2 = Live2DOptions {
        motion_mode: Live2DMotionMode::AnimationClipV2,
        force_bezier: false,
        ..Live2DOptions::default()
    };
    let mut claimed_dirs = std::collections::HashSet::new();
    let _outcome = export_live2d_model_with_context(
        &session.manager,
        &session.assembly_loader,
        moc_key,
        &session.container_map,
        Some(&session.containers_by_object),
        Path::new(""),
        &opts_v2,
        Some(&[clip_key]),
        false,
        &mut claimed_dirs,
        &sink,
    )
    .unwrap();
    let files_v2 = sink.into_files();
    let m2 = files_v2
        .iter()
        .find(|(k, _)| k.ends_with(".motion3.json"))
        .expect("ConstantClip-only motion must be exported");
    let j2: serde_json::Value = serde_json::from_slice(m2.1).unwrap();
    assert_eq!(j2["Curves"].as_array().unwrap().len(), 1);
    assert!((j2["Curves"][0]["Segments"][1].as_f64().unwrap() - 0.42).abs() < 1e-4);
}

// =========================================================================
// Item 14: Transactional session load preserves previous state on failure
// =========================================================================

#[test]
fn item_14_transactional_session_load_preserves_previous_on_error() {
    let sf = build_hero_scene_sf();
    let tmp = tempfile::tempdir().unwrap();
    let good = tmp.path().join("good.assets");
    std::fs::write(&good, &sf).unwrap();

    let mut session = StudioSession::new();
    let ov1 = session.load_paths(&[good]).unwrap();
    assert_eq!(ov1.file_count, 1);
    let prev_count = session.assets.len();
    assert!(prev_count > 0);

    // Failed load MUST NOT wipe the previously loaded session!
    let missing = tmp.path().join("does_not_exist.bundle");
    assert!(session.load_paths(&[missing]).is_err());
    assert_eq!(session.overview.file_count, 1);
    assert_eq!(session.assets.len(), prev_count);
    assert!(!session.scene_nodes.is_empty());
}

// =========================================================================
// Item 15: Exact 64-bit PathID string serialization & numerical sorting
// =========================================================================

#[test]
fn item_15_64bit_path_id_exact_json_and_numeric_sort() {
    let pids = [
        9007199254740993i64,
        9007199254740992i64,
        -9007199254740993i64,
        i64::MAX,
        i64::MIN,
    ];
    let blobs: Vec<(i64, i32, Vec<u8>)> = pids
        .iter()
        .enumerate()
        .map(|(i, &pid)| (pid, ClassIDType::TextAsset as i32, build_text_asset_blob(&format!("t{i}"), b"ok")))
        .collect();
    let sf = build_serialized_file_v22("2022.3.20f1", &blobs, &[]);

    let mut session = StudioSession::new();
    session.load_from_memory("big_ids.assets".into(), sf).unwrap();

    // JSON serialization emits exact decimal strings (never rounded IEEE-754 floats!)
    let json_str = serde_json::to_string(&session.assets).unwrap();
    let arr: serde_json::Value = serde_json::from_str(&json_str).unwrap();
    let serialized_pids: Vec<String> = arr
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["path_id"].as_str().expect("path_id must serialize as string").to_string())
        .collect();
    for &pid in &pids {
        assert!(serialized_pids.contains(&pid.to_string()), "missing exact PathID {pid}");
    }

    // Sorting by SortColumn::PathId orders numerically by exact i64!
    let sorted_ids = session
        .query_assets(&AssetListQuery {
            search_text: String::new(),
            filter_mode: FilterMode::Include,
            selected_types: vec![],
            sort_column: Some(SortColumn::PathId),
            reverse_sort: false,
        })
        .unwrap();
    let sorted_pids: Vec<i64> = sorted_ids.iter().map(|&id| session.assets[id].path_id).collect();
    assert_eq!(
        sorted_pids,
        vec![i64::MIN, -9007199254740993, 9007199254740992, 9007199254740993, i64::MAX]
    );
}

// =========================================================================
// Item 16: Real FBX 7.4 (32-bit) vs 7.5 (64-bit) & active FBX options
// =========================================================================

fn parse_fbx_binary_top_level_nodes(bytes: &[u8]) -> (u32, Vec<String>) {
    assert!(bytes.starts_with(b"Kaydara FBX Binary  \0\x1a\0"));
    let version = u32::from_le_bytes(bytes[23..27].try_into().unwrap());
    let is_64 = version >= 7500;
    let mut pos = 27usize;
    let mut names = Vec::new();
    loop {
        if is_64 {
            let end_offset = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap()) as usize;
            let num_props = u64::from_le_bytes(bytes[pos + 8..pos + 16].try_into().unwrap());
            let prop_len = u64::from_le_bytes(bytes[pos + 16..pos + 24].try_into().unwrap());
            let name_len = bytes[pos + 24] as usize;
            if end_offset == 0 && num_props == 0 && prop_len == 0 && name_len == 0 {
                break;
            }
            let name = String::from_utf8(bytes[pos + 25..pos + 25 + name_len].to_vec()).unwrap();
            names.push(name);
            assert!(end_offset > pos && end_offset <= bytes.len());
            pos = end_offset;
        } else {
            let end_offset = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let num_props = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            let prop_len = u32::from_le_bytes(bytes[pos + 8..pos + 12].try_into().unwrap());
            let name_len = bytes[pos + 12] as usize;
            if end_offset == 0 && num_props == 0 && prop_len == 0 && name_len == 0 {
                break;
            }
            let name = String::from_utf8(bytes[pos + 13..pos + 13 + name_len].to_vec()).unwrap();
            names.push(name);
            assert!(end_offset > pos && end_offset <= bytes.len());
            pos = end_offset;
        }
    }
    (version, names)
}

#[test]
fn item_16_fbx_74_vs_75_binary_and_options_have_real_effect() {
    // Build model with an empty unused node, 2 UV channels, and redundant linear animation keys
    let mut has_uv = [false; 8];
    has_uv[0] = true;
    has_uv[1] = true;
    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 0,
            name: "Root".into(),
            path: "Root".into(),
            transform_key: None,
            local_position: Vector3::new(0.0, 0.0, 0.0),
            local_rotation: Quaternion::new(0.0, 0.0, 0.0, 1.0),
            local_scale: Vector3::new(1.0, 1.0, 1.0),
            children: vec![
                ImportedFrame {
                    node_id: 1,
                    name: "MeshNode".into(),
                    path: "Root/MeshNode".into(),
                    transform_key: None,
                    local_position: Vector3::new(0.0, 0.0, 0.0),
                    local_rotation: Quaternion::new(0.0, 0.0, 0.0, 1.0),
                    local_scale: Vector3::new(1.0, 1.0, 1.0),
                    children: vec![],
                },
                ImportedFrame {
                    node_id: 2,
                    name: "EmptyUnusedNode".into(),
                    path: "Root/EmptyUnusedNode".into(),
                    transform_key: None,
                    local_position: Vector3::new(0.0, 0.0, 0.0),
                    local_rotation: Quaternion::new(0.0, 0.0, 0.0, 1.0),
                    local_scale: Vector3::new(1.0, 1.0, 1.0),
                    children: vec![],
                },
            ],
        },
        meshes: vec![ImportedMesh {
            path: "Root/MeshNode".into(),
            node_id: 1,
            vertices: vec![
                ImportedVertex {
                    position: Vector3::new(0.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::new(0.0, 0.0, 0.0, 0.0),
                    uvs: vec![Vector2::new(0.0, 0.0), Vector2::new(0.1, 0.2)],
                    color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
                ImportedVertex {
                    position: Vector3::new(1.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::new(0.0, 0.0, 0.0, 0.0),
                    uvs: vec![Vector2::new(1.0, 0.0), Vector2::new(0.3, 0.4)],
                    color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
                ImportedVertex {
                    position: Vector3::new(0.0, 1.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::new(0.0, 0.0, 0.0, 0.0),
                    uvs: vec![Vector2::new(0.0, 1.0), Vector2::new(0.5, 0.6)],
                    color: Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
            ],
            has_normal: true,
            has_tangent: false,
            has_color: false,
            has_uv,
            submeshes: vec![ImportedSubmesh {
                indices: vec![0, 1, 2],
                material_name: None,
                material_index: None,
            }],
            bones: vec![],
            morphs: vec![],
        }],
        materials: vec![],
        textures: vec![],
        animations: vec![ImportedAnimation {
            name: "Spin".into(),
            sample_rate: 30.0,
            tracks: vec![ImportedAnimationTrack {
                path: "Root/MeshNode".into(),
                node_id: Some(1),
                translations: vec![],
                rotations: vec![
                    AnimKeyVec3 { time: 0.0, value: Vector3::new(0.0, 0.0, 0.0) },
                    AnimKeyVec3 { time: 0.5, value: Vector3::new(0.0, 45.05, 0.0) }, // almost collinear (err 0.05 deg)
                    AnimKeyVec3 { time: 1.0, value: Vector3::new(0.0, 90.0, 0.0) },
                ],
                scalings: vec![],
                blend_shapes: HashMap::new(),
            }],
        }],
    };

    // Binary 7.4 vs Binary 7.5 structural validation
    let mut s74 = FbxSettings::default();
    s74.fbx_format = 0;
    s74.fbx_version_index = 3;
    let sink74 = MemorySink::new();
    export_fbx_with_sink_opts(&model, Path::new("v74.fbx"), &s74, true, Path::new(""), &sink74).unwrap();
    let (v74, nodes74) = parse_fbx_binary_top_level_nodes(&sink74.into_files()["v74.fbx"]);
    assert_eq!(v74, 7400);
    assert!(nodes74.contains(&"Objects".to_string()));

    let mut s75 = s74.clone();
    s75.fbx_version_index = 4;
    let sink75 = MemorySink::new();
    export_fbx_with_sink_opts(&model, Path::new("v75.fbx"), &s75, true, Path::new(""), &sink75).unwrap();
    let (v75, nodes75) = parse_fbx_binary_top_level_nodes(&sink75.into_files()["v75.fbx"]);
    assert_eq!(v75, 7500);
    assert_eq!(nodes74, nodes75);

    // ASCII 7.5 + export_all_nodes=false prunes EmptyUnusedNode + export_all_uvs_as_diffuse_maps emits UV 0 & 1
    let mut s_opts = FbxSettings::default();
    s_opts.fbx_format = 1;
    s_opts.fbx_version_index = 4;
    s_opts.export_all_nodes = false;
    s_opts.export_all_uvs_as_diffuse_maps = true;
    s_opts.euler_filter = true;
    s_opts.filter_precision = 0.25; // prunes middle key (error 0.05 < 0.25) -> 2 keys
    let sink_a = MemorySink::new();
    export_fbx_with_sink_opts(&model, Path::new("a.fbx"), &s_opts, true, Path::new(""), &sink_a).unwrap();
    let ascii_a = String::from_utf8(sink_a.into_files()["a.fbx"].clone()).unwrap();
    assert!(ascii_a.contains("; FBX 7.5.0 project file"));
    assert!(!ascii_a.contains("EmptyUnusedNode"), "export_all_nodes=false must prune unused nodes");
    assert!(ascii_a.contains("LayerElementUV: 0") && ascii_a.contains("LayerElementUV: 1"));

    // Tighter filter_precision=0.001 keeps all 3 keys -> output differs!
    s_opts.filter_precision = 0.001;
    s_opts.export_all_nodes = true;
    let sink_b = MemorySink::new();
    export_fbx_with_sink_opts(&model, Path::new("b.fbx"), &s_opts, true, Path::new(""), &sink_b).unwrap();
    let ascii_b = String::from_utf8(sink_b.into_files()["b.fbx"].clone()).unwrap();
    assert!(ascii_b.contains("EmptyUnusedNode"));
    assert!(ascii_a.contains("KeyTime: *2") && ascii_b.contains("KeyTime: *3"));
}

// =========================================================================
// Item 17: Sprite preview respects RGBA channel toggles & consistent status hint
// =========================================================================

#[test]
fn item_17_sprite_preview_respects_channel_mask_and_status_hint() {
    let guid = [3u8; 16];
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (3, ClassIDType::Texture2D as i32, build_texture2d_blob("ColorTex", 4, 4, &solid_rgba(240, 120, 60, 255), None)),
            (4, ClassIDType::Sprite as i32, build_sprite_blob("ColorSprite", guid, 1, 0, 3)),
        ],
        &[],
    );
    let mut session = StudioSession::new();
    session.load_from_memory("sprite.assets".into(), sf).unwrap();
    let sp_id = session.assets.iter().find(|a| a.type_string == "Sprite").unwrap().id;

    let full = session
        .get_asset_preview(sp_id, [true, true, true, true], true, false, SpriteMaskMode::Off)
        .unwrap();
    let no_red = session
        .get_asset_preview(sp_id, [false, true, true, true], true, false, SpriteMaskMode::Off)
        .unwrap();

    let (b64_full, hint) = match full {
        PreviewPayload::Image { png_base64, status_hint, .. } => (png_base64, status_hint),
        other => panic!("expected Image, got {other:?}"),
    };
    let b64_no_red = match no_red {
        PreviewPayload::Image { png_base64, .. } => png_base64,
        other => panic!("expected Image, got {other:?}"),
    };
    assert!(
        hint.contains("'Ctrl'+'R'/'G'/'B'/'A'") && !hint.contains("Ctrl+C"),
        "unexpected sprite status hint: {hint}"
    );
    assert_ne!(b64_full, b64_no_red, "disabling R channel must change Sprite preview pixels");

    let img_full = image::load_from_memory(&base64::engine::general_purpose::STANDARD.decode(&b64_full).unwrap())
        .unwrap()
        .to_rgba8();
    let img_no_red = image::load_from_memory(&base64::engine::general_purpose::STANDARD.decode(&b64_no_red).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!(img_full.get_pixel(0, 0).0[0], 240);
    assert_eq!(img_no_red.get_pixel(0, 0).0[0], 0);
    assert_eq!(img_no_red.get_pixel(0, 0).0[1], 120);
}

// =========================================================================
// Item 18: SerializedType Arc sharing & decompression/depth limits
// =========================================================================

#[test]
fn item_18_serialized_type_arc_sharing_and_resource_limits() {
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (1, ClassIDType::TextAsset as i32, build_text_asset_blob("a", b"1")),
            (2, ClassIDType::TextAsset as i32, build_text_asset_blob("b", b"2")),
        ],
        &[],
    );
    let mut mgr = AssetsManager::new();
    mgr.load_from_memory("shared_type.assets".into(), sf.clone()).unwrap();
    let r1 = mgr.make_object_reader(ObjectKey { file_index: 0, path_id: 1 }).unwrap();
    let r2 = mgr.make_object_reader(ObjectKey { file_index: 0, path_id: 2 }).unwrap();
    assert!(Arc::ptr_eq(
        r1.serialized_type.as_ref().unwrap(),
        r2.serialized_type.as_ref().unwrap()
    ));

    // Decompression byte limit enforced on GZip & UnityFS bundles
    let mut gz_enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz_enc.write_all(&vec![b'A'; 4096]).unwrap();
    let gz_bytes = gz_enc.finish().unwrap();
    let mut limited = AssetsManager::new();
    limited.options.max_decompressed_bytes = 512;
    assert!(limited.load_from_memory("bomb.assets.gz".into(), gz_bytes).is_err());

    let bundle_bytes = build_unityfs_bundle_multi(&[("CAB-big", &sf)]);
    let mut limited_b = AssetsManager::new();
    limited_b.options.max_decompressed_bytes = 128;
    assert!(limited_b.load_from_memory("big.bundle".into(), bundle_bytes).is_err());

    // Archive recursion depth limit enforced on nested ZIPs
    let mut nested = sf;
    for i in 0..5 {
        let mut z = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut z));
            zw.start_file(format!("inner_{i}.zip"), zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(&nested).unwrap();
            zw.finish().unwrap();
        }
        nested = z;
    }
    let mut depth_limited = AssetsManager::new();
    depth_limited.options.max_archive_depth = 2;
    assert!(depth_limited.load_from_memory("deep.zip".into(), nested).is_err());

    // Ensure FsSink containment rejects symlink escape on Unix
    #[cfg(unix)]
    {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        assert!(FsSink.ensure_contained(&root, &root.join("link/evil.txt")).is_err());
    }
}

// =========================================================================
// Pass 2 Regressions (Codex adversarial review findings)
// =========================================================================

#[test]
fn pass2_p0_overwrite_protection_merge_xml_and_fbx_textures() {
    let tmp = tempfile::tempdir().unwrap();
    let sf = build_hero_scene_sf();
    let mut session = StudioSession::new();
    session.export_options.overwrite_existing_files = false;
    session.export_options.fbx_settings.fbx_format = 1; // ASCII for easy inspection
    session.load_from_memory("hero.assets".into(), sf).unwrap();

    // 1. XML overwrite=false refuses to clobber pre-existing assets.xml
    let xml_path = tmp.path().join("assets.xml");
    std::fs::write(&xml_path, b"KEEP-XML").unwrap();
    let all_ids: Vec<usize> = (0..session.assets.len()).collect();
    assert!(session.export_xml_by_ids(&all_ids, &xml_path).is_err());
    assert_eq!(std::fs::read(&xml_path).unwrap(), b"KEEP-XML");
    // Explicit confirmed overwrite succeeds
    session
        .export_xml_by_ids_with_overwrite(&all_ids, &xml_path, true)
        .unwrap();
    assert!(std::fs::read_to_string(&xml_path).unwrap().contains("<Assets "));

    // 2. Scene merge overwrite=false refuses to clobber existing .fbx & .glb
    let node_id = session
        .scene_nodes
        .iter()
        .find(|n| n.game_object_path_id == Some(10))
        .unwrap()
        .id;
    let fbx_existing = tmp.path().join("merged.fbx");
    let glb_existing = tmp.path().join("merged.glb");
    std::fs::write(&fbx_existing, b"KEEP-FBX").unwrap();
    std::fs::write(&glb_existing, b"KEEP-GLB").unwrap();
    assert!(session
        .export_scene_objects_merge(&[node_id], &[], &fbx_existing, false)
        .is_err());
    assert_eq!(std::fs::read(&fbx_existing).unwrap(), b"KEEP-FBX");
    assert!(session
        .export_scene_objects_merge(&[node_id], &[], &glb_existing, true)
        .is_err());
    assert_eq!(std::fs::read(&glb_existing).unwrap(), b"KEEP-GLB");

    // 3. FBX companion textures disambiguate when overwrite=false AND FBX references the new name
    let tex_dir = tmp.path().join("fbx_tex");
    std::fs::create_dir_all(&tex_dir).unwrap();
    std::fs::write(tex_dir.join("Albedo.png"), b"PRE-EXISTING-TEX").unwrap();
    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "Root".into(),
            path: "Root".into(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![],
        },
        meshes: vec![],
        materials: vec![ImportedMaterial {
            name: "M".into(),
            object_key: ObjectKey {
                file_index: 0,
                path_id: 1,
            },
            diffuse: Color::new(1.0, 1.0, 1.0, 1.0),
            ambient: Color::new(0.0, 0.0, 0.0, 1.0),
            specular: Color::new(0.0, 0.0, 0.0, 1.0),
            emissive: Color::new(0.0, 0.0, 0.0, 1.0),
            reflection: Color::new(0.0, 0.0, 0.0, 1.0),
            shininess: 10.0,
            transparency: 0.0,
            textures: vec![ImportedMaterialTexture {
                texture_index: 0,
                name: "Albedo.png".into(),
                dest: 0,
                offset: Vector2::ZERO,
                scale: Vector2::ONE,
            }],
        }],
        textures: vec![ImportedTexture {
            name: "Albedo.png".into(),
            mime_type: "image/png".into(),
            data: b"NEW-TEX-BYTES".to_vec(),
        }],
        animations: vec![],
    };
    let mut settings = FbxSettings::default();
    settings.fbx_format = 1;
    let out_fbx = tex_dir.join("model.fbx");
    export_fbx_with_sink_opts(&model, &out_fbx, &settings, false, &tex_dir, &FsSink).unwrap();
    assert_eq!(
        std::fs::read(tex_dir.join("Albedo.png")).unwrap(),
        b"PRE-EXISTING-TEX"
    );
    assert_eq!(
        std::fs::read(tex_dir.join("Albedo (1).png")).unwrap(),
        b"NEW-TEX-BYTES"
    );
    let fbx_text = std::fs::read_to_string(&out_fbx).unwrap();
    assert!(
        fbx_text.contains("Albedo (1).png"),
        "FBX must reference the disambiguated texture filename"
    );
}

#[cfg(unix)]
#[test]
fn pass2_p0_extract_symlinked_unpacked_root_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let out_root = tmp.path().join("out");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&out_root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let web_path = tmp.path().join("demo.web");
    std::fs::write(&web_path, build_web_file(&[("hello.txt", b"secret")])).unwrap();
    std::os::unix::fs::symlink(&outside, out_root.join("demo.web_unpacked")).unwrap();

    let mgr = AssetsManager::new();
    let res = mgr.extract_archive_file_under_root(
        &web_path,
        &out_root,
        Path::new("demo.web_unpacked"),
        false,
    );
    assert!(res.is_err(), "symlinked _unpacked directory must be rejected");
    assert!(!outside.join("hello.txt").exists());
}

#[test]
fn pass2_p0_raw_attachment_shared_reservation_and_missing_ress_no_dangling() {
    let pixels = solid_rgba(12, 34, 56, 255);
    // Texture 1: inline named "Tex_data"; Texture 2: external .resS named "Tex"
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (
                1,
                ClassIDType::Texture2D as i32,
                build_texture2d_blob("Tex_data", 2, 2, &pixels, None),
            ),
            (
                2,
                ClassIDType::Texture2D as i32,
                build_texture2d_blob("Tex", 2, 2, &[], Some(("shared.resS", 0, pixels.len() as u32))),
            ),
        ],
        &[],
    );

    for overwrite in [false, true] {
        let mut session = StudioSession::new();
        session.export_options.overwrite_existing_files = overwrite;
        session.export_options.asset_group_option = AssetGroupOption::DoNotGroup;
        session
            .load_from_memory_files(vec![
                ("shared.assets".into(), sf.clone()),
                ("shared.resS".into(), pixels.clone()),
            ])
            .unwrap();

        let ids: Vec<usize> = (0..session.assets.len()).collect();
        let (summary, files) = session.export_by_ids_to_memory(&ids, ExportMode::Raw).unwrap();
        assert_eq!(summary.exported, 2);
        assert_eq!(summary.failed, 0);
        assert_eq!(
            files.len(),
            3,
            "overwrite={overwrite}: must emit BOTH primary .dat files AND external _data attachment without colliding/omitting; got {:?}",
            files.keys().collect::<Vec<_>>()
        );
        assert!(
            files.values().any(|b| b == &pixels),
            "overwrite={overwrite}: external 16-byte .resS payload must be present"
        );
    }

    // Missing .resS MUST fail cleanly without writing a dangling primary .dat file
    let sf_missing = build_serialized_file_v22(
        "2022.3.20f1",
        &[(
            2,
            ClassIDType::Texture2D as i32,
            build_texture2d_blob("BrokenTex", 2, 2, &[], Some(("missing.resS", 0, 16))),
        )],
        &[],
    );
    let mut session_missing = StudioSession::new();
    session_missing.export_options.asset_group_option = AssetGroupOption::DoNotGroup;
    session_missing
        .load_from_memory("only.assets".into(), sf_missing)
        .unwrap();
    let (summary, files) = session_missing
        .export_by_ids_to_memory(&[0], ExportMode::Raw)
        .unwrap();
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.exported, 0);
    assert!(
        files.is_empty(),
        "missing external .resS must not leave dangling primary .dat: {:?}",
        files.keys().collect::<Vec<_>>()
    );
}

#[test]
fn pass2_p1_split_discovery_unicode_prefix_and_zip_empty_middle_and_duplicates() {
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[(1, ClassIDType::TextAsset as i32, build_text_asset_blob("hello", b"world"))],
        &[],
    );
    let mid = sf.len() / 2;

    // 1. Disk split discovery ignores unrelated `foo.assets.splitOther.split1` & Unicode filenames
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("foo.assets.split0"), &sf[..mid]).unwrap();
    std::fs::write(tmp.path().join("foo.assets.split1"), &sf[mid..]).unwrap();
    std::fs::write(tmp.path().join("foo.assets.splitOther.split1"), b"NOISE").unwrap();
    std::fs::write(tmp.path().join("中文边界测试文件.txt"), b"UTF8").unwrap();
    let mut mgr = AssetsManager::new();
    mgr.load_files_and_folders(&[tmp.path().join("foo.assets.split0")])
        .unwrap();
    assert_eq!(mgr.assets_file_list.len(), 1);

    // 2. ZIP with empty middle .split1 loads identically to memory input!
    let mut zip_empty_mid = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_empty_mid));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("part.assets.split0", opts).unwrap();
        zw.write_all(&sf[..mid]).unwrap();
        zw.start_file("part.assets.split1", opts).unwrap();
        zw.write_all(&[]).unwrap();
        zw.start_file("part.assets.split2", opts).unwrap();
        zw.write_all(&sf[mid..]).unwrap();
        zw.finish().unwrap();
    }
    let mut mgr_zip = AssetsManager::new();
    mgr_zip
        .load_from_memory("splits.zip".into(), zip_empty_mid)
        .unwrap();
    assert_eq!(mgr_zip.assets_file_list.len(), 1);

    // 3. ZIP with genuinely incomplete splits fails with Err!
    let mut zip_incomplete = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_incomplete));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("bad.assets.split0", opts).unwrap();
        zw.write_all(&sf[..mid]).unwrap();
        zw.start_file("bad.assets.split2", opts).unwrap();
        zw.write_all(&sf[mid..]).unwrap();
        zw.finish().unwrap();
    }
    let mut mgr_bad = AssetsManager::new();
    assert!(mgr_bad.load_from_memory("incomplete.zip".into(), zip_incomplete).is_err());

    // 4. ZIP with raw duplicate split entry name fails with Err (even though zip 8.6 collapses by_name)!
    // Write distinct names first (since ZipWriter rejects duplicates), then patch `dup.assets.split1` -> `dup.assets.split0`
    // in both local and central headers so the ZIP binary contains two identical Central Directory names!
    let mut zip_dup = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_dup));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("dup.assets.split0", opts).unwrap();
        zw.write_all(&sf[..mid]).unwrap();
        zw.start_file("dup.assets.split1", opts).unwrap();
        zw.write_all(&sf[mid..]).unwrap();
        zw.finish().unwrap();
    }
    let needle = b"dup.assets.split1";
    let replacement = b"dup.assets.split0";
    let mut patched = 0usize;
    let mut i = 0;
    while i + needle.len() <= zip_dup.len() {
        if &zip_dup[i..i + needle.len()] == needle {
            zip_dup[i..i + needle.len()].copy_from_slice(replacement);
            patched += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    assert_eq!(patched, 2, "expected to patch both LFH and CDH filenames");
    let mut mgr_dup = AssetsManager::new();
    assert!(mgr_dup.load_from_memory("dup.zip".into(), zip_dup).is_err());
}

#[test]
fn pass2_p1_transactional_load_rejects_unrecognized_and_malformed_zip() {
    let sf = build_hero_scene_sf();
    let mut session = StudioSession::new();
    session.load_from_memory("good.assets".into(), sf).unwrap();
    let orig_count = session.assets.len();
    assert!(orig_count > 0);

    // Plain unrecognized text file -> Err AND preserves previous session
    assert!(session
        .load_from_memory("README.md".into(), b"# Not a Unity asset".to_vec())
        .is_err());
    assert_eq!(session.assets.len(), orig_count);

    // Malformed ZIP bytes -> Err AND preserves previous session
    assert!(session
        .load_from_memory("broken.zip".into(), b"PK\x03\x04truncated_garbage".to_vec())
        .is_err());
    assert_eq!(session.assets.len(), orig_count);
}

#[test]
fn pass2_p1_scoped_ress_inside_single_webfile_and_single_zip() {
    let red = solid_rgba(255, 0, 0, 255);
    let green = solid_rgba(0, 255, 0, 255);
    let sf_a = build_serialized_file_v22(
        "2022.3.20f1",
        &[(
            1,
            ClassIDType::Texture2D as i32,
            build_texture2d_blob("TexA", 2, 2, &[], Some(("shared.resS", 0, red.len() as u32))),
        )],
        &[],
    );
    let sf_b = build_serialized_file_v22(
        "2022.3.20f1",
        &[(
            1,
            ClassIDType::Texture2D as i32,
            build_texture2d_blob("TexB", 2, 2, &[], Some(("shared.resS", 0, green.len() as u32))),
        )],
        &[],
    );

    let verify_colors = |session: &StudioSession, label: &str| {
        let mut pixels_by_name: HashMap<String, [u8; 4]> = HashMap::new();
        for a in &session.assets {
            if a.type_string == "Texture2D" {
                let p = session
                    .get_asset_preview(a.id, [true; 4], true, false, SpriteMaskMode::Off)
                    .unwrap();
                let b64 = match p {
                    PreviewPayload::Image { png_base64, .. } => png_base64,
                    other => panic!("{label}: expected Image, got {other:?}"),
                };
                let img = image::load_from_memory(
                    &base64::engine::general_purpose::STANDARD.decode(&b64).unwrap(),
                )
                .unwrap()
                .to_rgba8();
                pixels_by_name.insert(a.name.clone(), img.get_pixel(0, 0).0);
            }
        }
        assert_eq!(pixels_by_name.get("TexA"), Some(&[255, 0, 0, 255]), "{label}: TexA must be red");
        assert_eq!(pixels_by_name.get("TexB"), Some(&[0, 255, 0, 255]), "{label}: TexB must be green");
    };

    // 1. Single WebFile containing A/shared.* and B/shared.*
    let web = build_web_file(&[
        ("A/shared.assets", &sf_a),
        ("A/shared.resS", &red),
        ("B/shared.assets", &sf_b),
        ("B/shared.resS", &green),
    ]);
    let mut s_web = StudioSession::new();
    s_web.load_from_memory("pack.web".into(), web).unwrap();
    verify_colors(&s_web, "Single WebFile");

    // 2. Single ZIP containing A/shared.* and B/shared.*
    let mut zip_bytes = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_bytes));
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            ("A/shared.assets", sf_a.as_slice()),
            ("A/shared.resS", red.as_slice()),
            ("B/shared.assets", sf_b.as_slice()),
            ("B/shared.resS", green.as_slice()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    let mut s_zip = StudioSession::new();
    s_zip.load_from_memory("pack.zip".into(), zip_bytes).unwrap();
    verify_colors(&s_zip, "Single ZIP");
}

#[test]
fn pass2_p1_sprite_atlas_master_missing_render_key_falls_back_to_usable_variant() {
    let sprite_guid = [0xAAu8; 16];
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (
                10,
                ClassIDType::Texture2D as i32,
                build_texture2d_blob("VariantAtlasTex", 4, 4, &solid_rgba(0, 200, 50, 255), None),
            ),
            // Sprite references VariantAtlas (30) and has NO standalone texture (0)
            (
                20,
                ClassIDType::Sprite as i32,
                build_sprite_blob("HeroIcon", sprite_guid, 77, 30, 0),
            ),
            // Variant SpriteAtlas (30): has render_data_map pointing to VariantAtlasTex (10)
            (
                30,
                ClassIDType::SpriteAtlas as i32,
                build_sprite_atlas_blob("Atlas_Variant", 20, sprite_guid, 77, 10, true),
            ),
            // Master SpriteAtlas (40): lists sprite 20 in packed_sprites, but is MISSING its render_data_key (77)!
            (
                40,
                ClassIDType::SpriteAtlas as i32,
                build_sprite_atlas_blob("Atlas_Master", 20, sprite_guid, 999, 10, false),
            ),
        ],
        &[],
    );

    let mut session = StudioSession::new();
    session.load_from_memory("atlas_fallback.assets".into(), sf).unwrap();
    let sp_id = session.assets.iter().find(|a| a.type_string == "Sprite").unwrap().id;
    let payload = session
        .get_asset_preview(sp_id, [true; 4], true, false, SpriteMaskMode::Off)
        .expect("sprite must fall back to usable variant atlas when master lacks render_data_key");
    let b64 = match payload {
        PreviewPayload::Image { png_base64, .. } => png_base64,
        other => panic!("expected Image preview, got {other:?}"),
    };
    let img = image::load_from_memory(
        &base64::engine::general_purpose::STANDARD.decode(&b64).unwrap(),
    )
    .unwrap()
    .to_rgba8();
    assert_eq!(img.get_pixel(0, 0).0, [0, 200, 50, 255]);
}

#[test]
fn pass2_p1_fbx_skin_bind_transforms_and_uv_binding_disable() {
    use assetstudio_core::math::Matrix4x4;

    let mut has_uv = [false; 8];
    has_uv[0] = true;
    has_uv[1] = true;
    // Mesh is at global (10, 5, 0) via Root (10, 0, 0) -> MeshNode (0, 5, 0).
    // Bone bindPose (mesh_local -> bone_local) is translation (0, -3, 0), so bone world is (10, 8, 0).
    let bind_pose = Matrix4x4::from_slice([
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, -3.0,
        0.0, 0.0, 1.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]);
    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "Root".into(),
            path: "Root".into(),
            local_position: Vector3::new(10.0, 0.0, 0.0),
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![
                ImportedFrame {
                    node_id: 2,
                    transform_key: None,
                    name: "MeshNode".into(),
                    path: "Root/MeshNode".into(),
                    local_position: Vector3::new(0.0, 5.0, 0.0),
                    local_rotation: Quaternion::IDENTITY,
                    local_scale: Vector3::ONE,
                    children: vec![],
                },
                ImportedFrame {
                    node_id: 3,
                    transform_key: None,
                    name: "Bone0".into(),
                    path: "Root/Bone0".into(),
                    local_position: Vector3::new(0.0, 8.0, 0.0),
                    local_rotation: Quaternion::IDENTITY,
                    local_scale: Vector3::ONE,
                    children: vec![],
                },
            ],
        },
        meshes: vec![ImportedMesh {
            node_id: 2,
            path: "Root/MeshNode".into(),
            vertices: vec![
                ImportedVertex {
                    position: Vector3::new(0.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![Vector2::new(0.0, 0.0), Vector2::new(0.5, 0.5)],
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                ImportedVertex {
                    position: Vector3::new(1.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![Vector2::new(1.0, 0.0), Vector2::new(0.5, 0.5)],
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                ImportedVertex {
                    position: Vector3::new(0.0, 1.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![Vector2::new(0.0, 1.0), Vector2::new(0.5, 0.5)],
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
            ],
            submeshes: vec![ImportedSubmesh {
                material_index: None,
                material_name: None,
                indices: vec![0, 1, 2],
            }],
            bones: vec![ImportedBone {
                node_id: Some(3),
                path: "Root/Bone0".into(),
                matrix: bind_pose,
            }],
            morphs: vec![],
            has_normal: true,
            has_uv,
            has_tangent: false,
            has_color: false,
        }],
        materials: vec![],
        textures: vec![],
        animations: vec![],
    };

    let mut settings = FbxSettings::default();
    settings.fbx_format = 1;
    settings.export_all_uvs_as_diffuse_maps = false;
    settings.uv_bindings.insert(1, 0); // Disable UV channel 1!

    let sink = MemorySink::new();
    export_fbx_with_sink_opts(&model, Path::new("skin_uv.fbx"), &settings, true, Path::new(""), &sink)
        .unwrap();
    let ascii = String::from_utf8(sink.into_files()["skin_uv.fbx"].clone()).unwrap();

    // Verify UV1 was omitted while UV0 was kept
    assert!(ascii.contains("LayerElementUV: 0"));
    assert!(
        !ascii.contains("LayerElementUV: 1"),
        "uv_bindings[1] = 0 must disable LayerElementUV 1"
    );

    // Verify Transform has mesh world translation (10, 5, 0) in row 3 (indices 12..15)
    // and TransformLink has bone world translation (10, 8, 0) in row 3 (indices 12..15)
    let transform_line = ascii
        .lines()
        .skip_while(|l| !l.contains("Transform: *16"))
        .nth(1)
        .expect("Transform array line");
    let link_line = ascii
        .lines()
        .skip_while(|l| !l.contains("TransformLink: *16"))
        .nth(1)
        .expect("TransformLink array line");
    assert!(
        transform_line.contains("10,5,0,1"),
        "expected mesh global transform translation (10,5,0) in FBX Transform, got: {transform_line}"
    );
    assert!(
        link_line.contains("10,8,0,1"),
        "expected bone global bind transform translation (10,8,0) in FBX TransformLink, got: {link_line}"
    );
}

#[test]
fn pass2_p1_glb_gt256_bones_stub_joint_progressive_morphs_and_empty_merge_rejected() {
    use assetstudio_core::math::Matrix4x4;
    use assetstudio_export::model::{AnimKeyF32, ModelConverter};

    // 1. Reject empty merge conversion
    let mgr = AssetsManager::new();
    assert!(ModelConverter::convert_merged_game_objects(&mgr, "Empty", &[], ImageFormat::Png, None).is_err());

    // 2. Empty-mesh model produces valid GLB with NO empty buffer / BIN chunk
    let empty_model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "OnlyRoot".into(),
            path: "OnlyRoot".into(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![],
        },
        meshes: vec![],
        materials: vec![],
        textures: vec![],
        animations: vec![],
    };
    let empty_sink = MemorySink::new();
    export_glb_with_sink_opts(&empty_model, Path::new("empty.glb"), Path::new(""), &empty_sink)
        .unwrap();
    let empty_bytes = empty_sink.into_files()["empty.glb"].clone();
    let json_len = u32::from_le_bytes(empty_bytes[12..16].try_into().unwrap()) as usize;
    assert_eq!(empty_bytes.len(), 20 + json_len, "zero-byte BIN chunk must be omitted");
    let empty_json: serde_json::Value =
        serde_json::from_slice(&empty_bytes[20..20 + json_len]).unwrap();
    assert!(empty_json.get("buffers").is_none());

    // 3. >256 bones (260 joints, 259 missing -> stubs!) + progressive 2-keyframe morphs ([50, 100])
    let mut bones = Vec::with_capacity(260);
    for i in 0..260 {
        bones.push(ImportedBone {
            node_id: if i == 0 { Some(2) } else { None },
            path: format!("Root/Bone_{i}"),
            matrix: Matrix4x4::IDENTITY,
        });
    }
    let mut blend_tracks = HashMap::new();
    blend_tracks.insert(
        "Smile".to_string(),
        vec![
            AnimKeyF32 { time: 0.0, value: 50.0 },
            AnimKeyF32 { time: 1.0, value: 75.0 },
        ],
    );
    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "Root".into(),
            path: "Root".into(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![ImportedFrame {
                node_id: 2,
                transform_key: None,
                name: "Bone_0".into(),
                path: "Root/Bone_0".into(),
                local_position: Vector3::ZERO,
                local_rotation: Quaternion::IDENTITY,
                local_scale: Vector3::ONE,
                children: vec![],
            }],
        },
        meshes: vec![ImportedMesh {
            node_id: 1,
            path: "Root".into(),
            vertices: vec![
                ImportedVertex {
                    position: Vector3::new(0.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [258, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                ImportedVertex {
                    position: Vector3::new(1.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [259, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
                ImportedVertex {
                    position: Vector3::new(0.0, 1.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                },
            ],
            submeshes: vec![ImportedSubmesh {
                material_index: None,
                material_name: None,
                indices: vec![0, 1, 2],
            }],
            bones,
            morphs: vec![ImportedMorphChannel {
                name: "Smile".into(),
                keyframes: vec![
                    ImportedMorphKeyframe {
                        weight: 50.0,
                        has_normals: false,
                        vertices: vec![ImportedMorphVertex {
                            index: 0,
                            position: Vector3::new(0.0, 0.5, 0.0),
                            normal: Vector3::ZERO,
                        }],
                    },
                    ImportedMorphKeyframe {
                        weight: 100.0,
                        has_normals: false,
                        vertices: vec![ImportedMorphVertex {
                            index: 0,
                            position: Vector3::new(0.0, 2.0, 0.0),
                            normal: Vector3::ZERO,
                        }],
                    },
                ],
            }],
            has_normal: true,
            has_uv: [false; 8],
            has_tangent: false,
            has_color: false,
        }],
        materials: vec![],
        textures: vec![],
        animations: vec![ImportedAnimation {
            name: "FaceAnim".into(),
            sample_rate: 30.0,
            tracks: vec![ImportedAnimationTrack {
                node_id: Some(1),
                path: "Root".into(),
                translations: vec![],
                rotations: vec![],
                scalings: vec![],
                blend_shapes: blend_tracks,
            }],
        }],
    };

    let sink = MemorySink::new();
    export_glb_with_sink_opts(&model, Path::new("rig260.glb"), Path::new(""), &sink).unwrap();
    let (json, bin) = parse_glb(&sink.into_files()["rig260.glb"]);

    // Verify UNSIGNED_SHORT (5123) JOINTS_0 and full 260-joint skin with stubs
    let joints_acc_idx = json["meshes"][0]["primitives"][0]["attributes"]["JOINTS_0"]
        .as_u64()
        .unwrap() as usize;
    assert_eq!(json["accessors"][joints_acc_idx]["componentType"], 5123);
    assert_eq!(json["skins"][0]["joints"].as_array().unwrap().len(), 260);
    // Verify vertex 0 bone_index[0] == 258 (not clamped to 255!)
    let j_bv = json["accessors"][joints_acc_idx]["bufferView"].as_u64().unwrap() as usize;
    let j_off = json["bufferViews"][j_bv]["byteOffset"].as_u64().unwrap() as usize;
    let v0_j0 = u16::from_le_bytes(bin[j_off..j_off + 2].try_into().unwrap());
    assert_eq!(v0_j0, 258);

    // Verify BOTH progressive morph keyframes emitted AND evaluated accurately ([1.0, 0.0] at 50; [0.5, 0.5] at 75)
    assert_eq!(json["meshes"][0]["primitives"][0]["targets"].as_array().unwrap().len(), 2);
    let anim_out_acc = json["animations"][0]["samplers"][0]["output"].as_u64().unwrap() as usize;
    let w_bv = json["accessors"][anim_out_acc]["bufferView"].as_u64().unwrap() as usize;
    let w_off = json["bufferViews"][w_bv]["byteOffset"].as_u64().unwrap() as usize;
    let weights: Vec<f32> = (0..4)
        .map(|k| f32::from_le_bytes(bin[w_off + k * 4..w_off + (k + 1) * 4].try_into().unwrap()))
        .collect();
    assert!((weights[0] - 1.0).abs() < 1e-4 && weights[1].abs() < 1e-4, "at raw_w=50 expected [1,0], got {weights:?}");
    assert!((weights[2] - 0.5).abs() < 1e-4 && (weights[3] - 0.5).abs() < 1e-4, "at raw_w=75 expected [0.5,0.5], got {weights:?}");
}

#[test]
fn pass2_p1_resource_limits_nested_webfile_depth_and_shared_budget() {
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[(1, ClassIDType::TextAsset as i32, build_text_asset_blob("deep", b"payload"))],
        &[],
    );
    // 1. 20-level nested WebFile MUST fail under default max_archive_depth (16)!
    let mut nested_web = sf.clone();
    for i in 0..20 {
        nested_web = build_web_file(&[(&format!("layer_{i}.web"), &nested_web)]);
    }
    let mut mgr_depth = AssetsManager::new();
    assert!(
        mgr_depth.load_from_memory("deep20.web".into(), nested_web).is_err(),
        "20-level nested WebFile must be rejected by default max_archive_depth=16"
    );

    // 2. Shared decompression budget enforced across nested ZIP entries
    let big_entry = vec![b'Z'; 600];
    let mut inner1 = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut inner1));
        zw.start_file("a.bin", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&big_entry).unwrap();
        zw.finish().unwrap();
    }
    let mut inner2 = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut inner2));
        zw.start_file("b.bin", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&big_entry).unwrap();
        zw.finish().unwrap();
    }
    let mut outer = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut outer));
        zw.start_file("one.zip", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&inner1).unwrap();
        zw.start_file("two.zip", zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&inner2).unwrap();
        zw.finish().unwrap();
    }
    let mut mgr_budget = AssetsManager::new();
    mgr_budget.options.max_decompressed_bytes = 1000;
    assert!(
        mgr_budget.load_from_memory("shared_budget.zip".into(), outer).is_err(),
        "cumulative nested ZIP decompression exceeding shared budget must fail"
    );
}

#[test]
fn pass2_p2_asmo_zero_version_and_scene_grouping_without_tree() {
    // 1. Stripped UnityVersion "0.0.0" normalizes to CustomUnityVersion: null in .asmo
    let mut opts = GameSpecificOptions::default();
    opts.custom_unity_version = Some(UnityVersion::parse("0.0.0").unwrap());
    let asmo_bytes = opts.to_asmo_bytes().unwrap();
    assert!(asmo_bytes.starts_with(b"ASMO") && asmo_bytes.len() > 16);
    let b64_payload = std::str::from_utf8(&asmo_bytes[16..]).unwrap();
    let json_bytes = base64::engine::general_purpose::STANDARD
        .decode(b64_payload)
        .unwrap();
    let json_text = String::from_utf8(json_bytes).unwrap();
    let val: serde_json::Value = serde_json::from_str(&json_text).unwrap();
    assert!(
        val["CustomUnityVersion"].is_null(),
        "stripped 0.0.0 must serialize as null for AssetStudioMod compatibility: {json_text}"
    );
    let reparsed = GameSpecificOptions::load_asmo_bytes(&asmo_bytes).unwrap();
    assert!(reparsed.custom_unity_version.is_none());

    // 2. SceneHierarchy grouping works identically even when build_tree_structure == false
    let sf = build_hero_scene_sf();
    let mut session_tree = StudioSession::new();
    session_tree.build_tree_structure = true;
    session_tree.export_options.asset_group_option = AssetGroupOption::SceneHierarchy;
    session_tree.load_from_memory("no_tree.assets".into(), sf.clone()).unwrap();
    let mesh_id_tree = session_tree.assets.iter().find(|a| a.type_string == "Mesh").unwrap().id;
    let (_, files_tree) = session_tree
        .export_by_ids_to_memory(&[mesh_id_tree], ExportMode::Convert)
        .unwrap();

    let mut session = StudioSession::new();
    session.build_tree_structure = false;
    session.export_options.asset_group_option = AssetGroupOption::SceneHierarchy;
    session.load_from_memory("no_tree.assets".into(), sf).unwrap();
    assert!(session.scene_nodes.is_empty(), "UI tree must stay empty when disabled");
    let mesh_id = session.assets.iter().find(|a| a.type_string == "Mesh").unwrap().id;
    let (summary, files) = session
        .export_by_ids_to_memory(&[mesh_id], ExportMode::Convert)
        .unwrap();
    assert_eq!(summary.exported, 1);
    let keys_no_tree: Vec<&String> = files.keys().collect();
    let keys_with_tree: Vec<&String> = files_tree.keys().collect();
    assert_eq!(
        keys_no_tree, keys_with_tree,
        "SceneHierarchy export paths must match whether UI tree is enabled or disabled"
    );
    assert!(
        files.keys().any(|k| k.contains("/HeroRoot/")),
        "Mesh must still group under SceneHierarchy when UI tree is disabled; got {keys_no_tree:?}"
    );
}

// =========================================================================
// Pass 3 Regressions (Codex third-pass verification findings)
// =========================================================================

#[test]
fn pass3_p0_fbx_merge_overwrite_primary_preserves_unrelated_textures() {
    use assetstudio_export::fbx::export_fbx_with_sink_full;

    let tmp = tempfile::tempdir().unwrap();
    let fbx_path = tmp.path().join("Hero.fbx");
    let tex_path = tmp.path().join("Albedo.png");
    std::fs::write(&fbx_path, b"OLD-FBX").unwrap();
    std::fs::write(&tex_path, b"UNRELATED-PNG").unwrap();

    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "Root".into(),
            path: "Root".into(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![],
        },
        meshes: vec![],
        materials: vec![ImportedMaterial {
            name: "M".into(),
            object_key: ObjectKey {
                file_index: 0,
                path_id: 1,
            },
            diffuse: Color::new(1.0, 1.0, 1.0, 1.0),
            ambient: Color::new(0.0, 0.0, 0.0, 1.0),
            specular: Color::new(0.0, 0.0, 0.0, 1.0),
            emissive: Color::new(0.0, 0.0, 0.0, 1.0),
            reflection: Color::new(0.0, 0.0, 0.0, 1.0),
            shininess: 10.0,
            transparency: 0.0,
            textures: vec![ImportedMaterialTexture {
                texture_index: 0,
                name: "Albedo.png".into(),
                dest: 0,
                offset: Vector2::ZERO,
                scale: Vector2::ONE,
            }],
        }],
        textures: vec![ImportedTexture {
            name: "Albedo.png".into(),
            mime_type: "image/png".into(),
            data: b"MODEL-PNG".to_vec(),
        }],
        animations: vec![],
    };

    let mut settings = FbxSettings::default();
    settings.fbx_format = 1; // ASCII
    // Primary FBX confirmed via Save As (overwrite_primary=true), global overwrite off (overwrite_textures=false)
    export_fbx_with_sink_full(&model, &fbx_path, &settings, true, false, tmp.path(), &FsSink)
        .unwrap();
    let fbx_text = std::fs::read_to_string(&fbx_path).unwrap();
    assert!(fbx_text.contains("FBXHeaderExtension"), "Hero.fbx should be replaced");
    assert_eq!(
        std::fs::read(&tex_path).unwrap(),
        b"UNRELATED-PNG",
        "pre-existing Albedo.png must NOT be overwritten when overwrite_textures=false"
    );
    assert_eq!(
        std::fs::read(tmp.path().join("Albedo (1).png")).unwrap(),
        b"MODEL-PNG"
    );
    assert!(fbx_text.contains("Albedo (1).png"));
}

#[test]
fn pass3_p1_ress_prefix_boundary_and_relative_parent_path() {
    let red = solid_rgba(255, 0, 0, 255);
    let green = solid_rgba(0, 255, 0, 255);

    // 1. Scope `A` MUST NOT match sibling `AB` when `A/shared.resS` does not exist and `AB`+`C` both have `shared.resS`
    let sf_ambig = build_serialized_file_v22(
        "2022.3.20f1",
        &[(
            1,
            ClassIDType::Texture2D as i32,
            build_texture2d_blob("AmbigTex", 2, 2, &[], Some(("shared.resS", 0, red.len() as u32))),
        )],
        &[],
    );
    let web_ambig = build_web_file(&[
        ("A/a.assets", &sf_ambig),
        ("AB/shared.resS", &red),
        ("C/shared.resS", &green),
    ]);
    let mut s_ambig = StudioSession::new();
    s_ambig.load_from_memory("ambig.web".into(), web_ambig).unwrap();
    let tid = s_ambig.assets.iter().find(|a| a.type_string == "Texture2D").unwrap().id;
    assert!(
        s_ambig
            .get_asset_preview(tid, [true; 4], true, false, SpriteMaskMode::Off)
            .is_err(),
        "scope A must treat AB and C as ambiguous instead of prefix-matching AB"
    );

    // 2. Relative parent path `../B/shared.resS` from `A/a.assets` MUST resolve `B/shared.resS` (green), NOT `A/shared.resS` (red)!
    let sf_rel = build_serialized_file_v22(
        "2022.3.20f1",
        &[(
            1,
            ClassIDType::Texture2D as i32,
            build_texture2d_blob(
                "RelTex",
                2,
                2,
                &[],
                Some(("../B/shared.resS", 0, green.len() as u32)),
            ),
        )],
        &[],
    );
    let web_rel = build_web_file(&[
        ("A/a.assets", &sf_rel),
        ("A/shared.resS", &red),
        ("B/shared.resS", &green),
    ]);
    let mut s_rel = StudioSession::new();
    s_rel.load_from_memory("rel.web".into(), web_rel).unwrap();
    let rtid = s_rel.assets.iter().find(|a| a.type_string == "Texture2D").unwrap().id;
    let payload = s_rel
        .get_asset_preview(rtid, [true; 4], true, false, SpriteMaskMode::Off)
        .unwrap();
    let b64 = match payload {
        PreviewPayload::Image { png_base64, .. } => png_base64,
        other => panic!("expected Image, got {other:?}"),
    };
    let img = image::load_from_memory(
        &base64::engine::general_purpose::STANDARD.decode(&b64).unwrap(),
    )
    .unwrap()
    .to_rgba8();
    assert_eq!(
        img.get_pixel(0, 0).0,
        [0, 255, 0, 255],
        "../B/shared.resS from A/a.assets must decode green from B/shared.resS"
    );
}

#[test]
fn pass3_p1_zip64_duplicate_split_rejected() {
    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[(1, ClassIDType::TextAsset as i32, build_text_asset_blob("z64", b"ok"))],
        &[],
    );
    let mid = sf.len() / 2;

    // Build a ZIP64 archive with 2 split entries (`large_file(true)` forces ZIP64 EOCD + locator),
    // then patch `dup.assets.split1` -> `dup.assets.split0` in both LFH and CDH.
    let mut z64 = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut z64));
        let opts = zip::write::SimpleFileOptions::default().large_file(true);
        zw.start_file("dup.assets.split0", opts).unwrap();
        zw.write_all(&sf[..mid]).unwrap();
        zw.start_file("dup.assets.split1", opts).unwrap();
        zw.write_all(&sf[mid..]).unwrap();
        zw.finish().unwrap();
    }
    // Also force 32-bit EOCD cd_offset sentinel = 0xFFFFFFFF so the ZIP64 EOCD path is exercised!
    let eocd_pos = z64
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .expect("EOCD signature");
    z64[eocd_pos + 16..eocd_pos + 20].copy_from_slice(&u32::MAX.to_le_bytes());
    let needle = b"dup.assets.split1";
    let repl = b"dup.assets.split0";
    let mut patched = 0usize;
    let mut i = 0;
    while i + needle.len() <= z64.len() {
        if &z64[i..i + needle.len()] == needle {
            z64[i..i + needle.len()].copy_from_slice(repl);
            patched += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    assert_eq!(patched, 2);

    let mut mgr = AssetsManager::new();
    assert!(
        mgr.load_from_memory("dup64.zip".into(), z64).is_err(),
        "ZIP64 archive with duplicate .split0 entries must be rejected"
    );
}

#[test]
fn pass3_p1_failed_mesh_dependency_fails_model_conversion_and_split() {
    // GameObject (10) -> Transform (11) + MeshFilter (12 -> broken Mesh 5) + MeshRenderer (13)
    let mut go = Vec::new();
    go.extend_from_slice(&3i32.to_le_bytes());
    write_pptr_v5(&mut go, 0, 11);
    write_pptr_v5(&mut go, 0, 12);
    write_pptr_v5(&mut go, 0, 13);
    go.extend_from_slice(&0i32.to_le_bytes());
    write_aligned_string(&mut go, "BrokenModel");

    let mut tr = Vec::new();
    write_pptr_v5(&mut tr, 0, 10);
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
        tr.extend_from_slice(&f.to_le_bytes());
    }
    tr.extend_from_slice(&0i32.to_le_bytes());
    write_pptr_v5(&mut tr, 0, 0);

    let mut mf = Vec::new();
    write_pptr_v5(&mut mf, 0, 10);
    write_pptr_v5(&mut mf, 0, 5);

    let mut mr = Vec::new();
    write_pptr_v5(&mut mr, 0, 10);
    mr.extend_from_slice(&[1, 1, 1, 1, 0, 1, 1, 1, 0, 0]);
    align4(&mut mr);
    mr.extend_from_slice(&1u32.to_le_bytes());
    mr.extend_from_slice(&0i32.to_le_bytes());
    mr.extend_from_slice(&65535u16.to_le_bytes());
    mr.extend_from_slice(&65535u16.to_le_bytes());
    for _ in 0..8 {
        mr.extend_from_slice(&0.0f32.to_le_bytes());
    }
    mr.extend_from_slice(&0i32.to_le_bytes()); // 0 materials
    mr.extend_from_slice(&0u16.to_le_bytes());
    mr.extend_from_slice(&0u16.to_le_bytes());
    write_pptr_v5(&mut mr, 0, 0);
    write_pptr_v5(&mut mr, 0, 0);
    write_pptr_v5(&mut mr, 0, 0);
    mr.extend_from_slice(&0i32.to_le_bytes());
    mr.extend_from_slice(&0i16.to_le_bytes());
    mr.extend_from_slice(&0i16.to_le_bytes());
    align4(&mut mr);

    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (5, ClassIDType::Mesh as i32, vec![0xFFu8; 8]), // Truncated/malformed Mesh -> ParseFailed!
            (10, ClassIDType::GameObject as i32, go),
            (11, ClassIDType::Transform as i32, tr),
            (12, ClassIDType::MeshFilter as i32, mf),
            (13, ClassIDType::MeshRenderer as i32, mr),
        ],
        &[],
    );

    let mut session = StudioSession::new();
    session.load_from_memory("broken_mesh.assets".into(), sf).unwrap();
    let node_id = session
        .scene_nodes
        .iter()
        .find(|n| n.game_object_path_id == Some(10))
        .unwrap()
        .id;

    // Merge MUST fail (no empty geometry-free GLB/FBX!)
    assert!(session
        .export_scene_objects_merge_to_memory(&[node_id], &[], "broken.glb", true)
        .is_err());

    // Split MUST count failed=1, exported=0 (NOT skipped=1, failed=0!)
    let (summary, files) = session
        .export_scene_objects_split_to_memory(&[node_id], &[], true)
        .unwrap();
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.exported, 0);
    assert!(files.is_empty());
}

#[test]
fn pass3_p1_empty_folder_and_malformed_asmo_preserve_session() {
    let tmp = tempfile::tempdir().unwrap();
    let empty_dir = tmp.path().join("empty_folder");
    std::fs::create_dir_all(&empty_dir).unwrap();

    let sf = build_hero_scene_sf();
    let mut session = StudioSession::new();
    session.load_from_memory("good.assets".into(), sf).unwrap();
    let prev_count = session.assets.len();
    assert!(prev_count > 0);

    // 1. Empty folder MUST fail and preserve previous session
    assert!(session.load_paths(&[empty_dir]).is_err());
    assert_eq!(session.assets.len(), prev_count);

    // 2. Malformed `.asmo`-only memory input MUST fail and preserve previous session
    assert!(session
        .load_from_memory_files(vec![("bad.asmo".into(), b"NOT-A-VALID-ASMO".to_vec())])
        .is_err());
    assert_eq!(session.assets.len(), prev_count);
}

#[test]
fn pass3_p1_glb_progressive_morph_crossing_threshold_inserts_midpoint() {
    use assetstudio_export::model::AnimKeyF32;

    let mut blend_tracks = HashMap::new();
    // Only 2 source keyframes: 0 -> 100 across [0.0, 1.0], crossing intermediate morph fullWeight 50.0 at t=0.5!
    blend_tracks.insert(
        "Smile".to_string(),
        vec![
            AnimKeyF32 { time: 0.0, value: 0.0 },
            AnimKeyF32 { time: 1.0, value: 100.0 },
        ],
    );
    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "Root".into(),
            path: "Root".into(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![],
        },
        meshes: vec![ImportedMesh {
            node_id: 1,
            path: "Root".into(),
            vertices: vec![
                ImportedVertex {
                    position: Vector3::new(0.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
                ImportedVertex {
                    position: Vector3::new(1.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
                ImportedVertex {
                    position: Vector3::new(0.0, 1.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
            ],
            submeshes: vec![ImportedSubmesh {
                material_index: None,
                material_name: None,
                indices: vec![0, 1, 2],
            }],
            bones: vec![],
            morphs: vec![ImportedMorphChannel {
                name: "Smile".into(),
                keyframes: vec![
                    ImportedMorphKeyframe {
                        weight: 50.0,
                        has_normals: false,
                        vertices: vec![ImportedMorphVertex {
                            index: 0,
                            position: Vector3::new(0.0, 0.5, 0.0),
                            normal: Vector3::ZERO,
                        }],
                    },
                    ImportedMorphKeyframe {
                        weight: 100.0,
                        has_normals: false,
                        vertices: vec![ImportedMorphVertex {
                            index: 0,
                            position: Vector3::new(0.0, 2.0, 0.0),
                            normal: Vector3::ZERO,
                        }],
                    },
                ],
            }],
            has_normal: true,
            has_uv: [false; 8],
            has_tangent: false,
            has_color: false,
        }],
        materials: vec![],
        textures: vec![],
        animations: vec![ImportedAnimation {
            name: "Cross".into(),
            sample_rate: 30.0,
            tracks: vec![ImportedAnimationTrack {
                node_id: Some(1),
                path: "Root".into(),
                translations: vec![],
                rotations: vec![],
                scalings: vec![],
                blend_shapes: blend_tracks,
            }],
        }],
    };

    let sink = MemorySink::new();
    export_glb_with_sink_opts(&model, Path::new("cross.glb"), Path::new(""), &sink).unwrap();
    let (json, bin) = parse_glb(&sink.into_files()["cross.glb"]);
    let in_acc = json["animations"][0]["samplers"][0]["input"].as_u64().unwrap() as usize;
    let out_acc = json["animations"][0]["samplers"][0]["output"].as_u64().unwrap() as usize;
    assert_eq!(json["accessors"][in_acc]["count"], 3, "must insert crossing keyframe at t=0.5");

    let t_bv = json["accessors"][in_acc]["bufferView"].as_u64().unwrap() as usize;
    let t_off = json["bufferViews"][t_bv]["byteOffset"].as_u64().unwrap() as usize;
    let times: Vec<f32> = (0..3)
        .map(|k| f32::from_le_bytes(bin[t_off + k * 4..t_off + (k + 1) * 4].try_into().unwrap()))
        .collect();
    assert!((times[0] - 0.0).abs() < 1e-4 && (times[1] - 0.5).abs() < 1e-4 && (times[2] - 1.0).abs() < 1e-4);

    let w_bv = json["accessors"][out_acc]["bufferView"].as_u64().unwrap() as usize;
    let w_off = json["bufferViews"][w_bv]["byteOffset"].as_u64().unwrap() as usize;
    let weights: Vec<f32> = (0..6)
        .map(|k| f32::from_le_bytes(bin[w_off + k * 4..w_off + (k + 1) * 4].try_into().unwrap()))
        .collect();
    // t=0 -> [0,0], t=0.5 -> [1,0], t=1.0 -> [0,1]
    assert!(weights[0].abs() < 1e-4 && weights[1].abs() < 1e-4);
    assert!((weights[2] - 1.0).abs() < 1e-4 && weights[3].abs() < 1e-4, "midpoint weights must be [1,0], got {:?}", &weights[2..4]);
    assert!(weights[4].abs() < 1e-4 && (weights[5] - 1.0).abs() < 1e-4);
}

#[test]
fn pass3_p1_concatenated_bundle_extract_shares_budget_and_disk_mode_enforces_budget() {
    let payload = vec![b'X'; 400];
    let b1 = build_unityfs_bundle_multi(&[("CAB-1", &payload)]);
    let b2 = build_unityfs_bundle_multi(&[("CAB-2", &payload)]);
    let mut concat = Vec::new();
    concat.extend_from_slice(&b1);
    concat.extend_from_slice(&b2);

    // 1. Concatenated bundle extraction shares cumulative budget (each is ~450B, total ~900B > 600B)
    let tmp = tempfile::tempdir().unwrap();
    let bundle_file = tmp.path().join("concat.bundle");
    std::fs::write(&bundle_file, &concat).unwrap();
    let mut mgr_ext = AssetsManager::new();
    mgr_ext.options.max_decompressed_bytes = 600;
    assert!(
        mgr_ext
            .extract_archive_file_under_root(&bundle_file, &tmp.path().join("out"), Path::new("sub"), false)
            .is_err(),
        "concatenated bundle extraction must enforce cumulative budget across all bundles"
    );

    // 2. Disk decompression mode ALSO enforces max_decompressed_bytes!
    let mut mgr_disk = AssetsManager::new();
    mgr_disk.options.decompress_to_disk = true;
    mgr_disk.options.max_decompressed_bytes = 200;
    assert!(
        mgr_disk.load_from_memory("disk_limit.bundle".into(), b1).is_err(),
        "decompress_to_disk=true must still enforce max_decompressed_bytes"
    );
}

#[test]
fn pass3_p1_live2d_token_isolation_hero_vs_hero2_and_parse_failed_tex() {
    let moc_bytes = build_minimal_moc3_bytes();
    // 1. Containerless file with `hero` and `hero2` models: `hero` must export ONLY `hero_tex`, NEVER `hero2_tex`!
    let sf_multi = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (1, ClassIDType::MonoBehaviour as i32, build_cubism_moc_mono_blob("hero.moc3", &moc_bytes)),
            (2, ClassIDType::MonoBehaviour as i32, build_cubism_moc_mono_blob("hero2.moc3", &moc_bytes)),
            (3, ClassIDType::Texture2D as i32, build_texture2d_blob("hero_tex", 4, 4, &solid_rgba(255, 0, 0, 255), None)),
            (4, ClassIDType::Texture2D as i32, build_texture2d_blob("hero2_tex", 4, 4, &solid_rgba(0, 255, 0, 255), None)),
        ],
        &[],
    );
    let mut s_multi = StudioSession::new();
    s_multi.load_from_memory("two_l2d.assets".into(), sf_multi).unwrap();
    let hero_id = s_multi
        .assets
        .iter()
        .find(|a| a.is_live2d_model && a.path_id == 1)
        .unwrap()
        .id;
    let (sum_multi, files_multi) = s_multi
        .export_live2d_to_memory(Some(&[hero_id]), None)
        .unwrap();
    assert_eq!(sum_multi.exported, 1);
    assert!(
        files_multi.keys().any(|k| k.ends_with("hero_tex.png")),
        "expected hero_tex.png in {:?}",
        files_multi.keys().collect::<Vec<_>>()
    );
    assert!(
        !files_multi.keys().any(|k| k.ends_with("hero2_tex.png")),
        "hero must NOT steal hero2_tex.png; got {:?}",
        files_multi.keys().collect::<Vec<_>>()
    );

    // 2. Live2D model whose sole Texture2D is ParseFailed -> counts failed=1, exported=0!
    let sf_broken = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (1, ClassIDType::MonoBehaviour as i32, build_cubism_moc_mono_blob("broken.moc3", &moc_bytes)),
            (2, ClassIDType::Texture2D as i32, vec![0xFFu8; 8]), // ParseFailed Texture2D
        ],
        &[],
    );
    let mut s_broken = StudioSession::new();
    s_broken.load_from_memory("broken_l2d.assets".into(), sf_broken).unwrap();
    let (sum_broken, _) = s_broken.export_live2d_to_memory(None, None).unwrap();
    assert_eq!(sum_broken.failed, 1, "ParseFailed texture with 0 exported textures must count as failed");
    assert_eq!(sum_broken.exported, 0);

    // 3. Unicode multi-model Live2D (`猫` vs `猫2`) MUST NOT panic on UTF-8 boundaries and must isolate textures + detect ParseFailed texture!
    let sf_uni = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (1, ClassIDType::MonoBehaviour as i32, build_cubism_moc_mono_blob("猫.moc3", &moc_bytes)),
            (2, ClassIDType::MonoBehaviour as i32, build_cubism_moc_mono_blob("猫2.moc3", &moc_bytes)),
            (3, ClassIDType::Texture2D as i32, build_texture2d_blob("猫_tex", 4, 4, &solid_rgba(255, 0, 0, 255), None)),
            (4, ClassIDType::Texture2D as i32, vec![0xFFu8; 8]), // ParseFailed texture -> 猫2 has 0 exported textures!
        ],
        &[],
    );
    let mut s_uni = StudioSession::new();
    s_uni.load_from_memory("unicode_l2d.assets".into(), sf_uni).unwrap();
    let (sum_uni, files_uni) = s_uni.export_live2d_to_memory(None, None).unwrap();
    assert_eq!(sum_uni.exported, 1, "猫 should succeed while textureless 猫2 fails due to ParseFailed texture");
    assert_eq!(sum_uni.failed, 1);
    assert!(files_uni.keys().any(|k| k.ends_with("猫_tex.png")));
}

#[test]
fn pass3_p1_unresolved_mesh_pptr_and_morph_overshoot_thresholds() {
    use assetstudio_export::model::AnimKeyF32;

    // 1. GameObject with MeshFilter pointing to missing external/non-existent Mesh (path_id=999) MUST fail!
    let mut go = Vec::new();
    go.extend_from_slice(&3i32.to_le_bytes());
    write_pptr_v5(&mut go, 0, 11);
    write_pptr_v5(&mut go, 0, 12);
    write_pptr_v5(&mut go, 0, 13);
    go.extend_from_slice(&0i32.to_le_bytes());
    write_aligned_string(&mut go, "MissingMeshGo");

    let mut tr = Vec::new();
    write_pptr_v5(&mut tr, 0, 10);
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
        tr.extend_from_slice(&f.to_le_bytes());
    }
    tr.extend_from_slice(&0i32.to_le_bytes());
    write_pptr_v5(&mut tr, 0, 0);

    let mut mf = Vec::new();
    write_pptr_v5(&mut mf, 0, 10);
    write_pptr_v5(&mut mf, 0, 999); // Non-null PPtr pointing to missing Mesh!

    let mut mr = Vec::new();
    write_pptr_v5(&mut mr, 0, 10);
    mr.extend_from_slice(&[1, 1, 1, 1, 0, 1, 1, 1, 0, 0]);
    align4(&mut mr);
    mr.extend_from_slice(&1u32.to_le_bytes());
    mr.extend_from_slice(&0i32.to_le_bytes());
    mr.extend_from_slice(&65535u16.to_le_bytes());
    mr.extend_from_slice(&65535u16.to_le_bytes());
    for _ in 0..8 {
        mr.extend_from_slice(&0.0f32.to_le_bytes());
    }
    mr.extend_from_slice(&0i32.to_le_bytes());
    mr.extend_from_slice(&0u16.to_le_bytes());
    mr.extend_from_slice(&0u16.to_le_bytes());
    write_pptr_v5(&mut mr, 0, 0);
    write_pptr_v5(&mut mr, 0, 0);
    write_pptr_v5(&mut mr, 0, 0);
    mr.extend_from_slice(&0i32.to_le_bytes());
    mr.extend_from_slice(&0i16.to_le_bytes());
    mr.extend_from_slice(&0i16.to_le_bytes());
    align4(&mut mr);

    let sf = build_serialized_file_v22(
        "2022.3.20f1",
        &[
            (10, ClassIDType::GameObject as i32, go),
            (11, ClassIDType::Transform as i32, tr),
            (12, ClassIDType::MeshFilter as i32, mf),
            (13, ClassIDType::MeshRenderer as i32, mr),
        ],
        &[],
    );
    let mut session = StudioSession::new();
    session.load_from_memory("missing_mesh.assets".into(), sf).unwrap();
    let node_id = session
        .scene_nodes
        .iter()
        .find(|n| n.game_object_path_id == Some(10))
        .unwrap()
        .id;
    let (sum, _) = session
        .export_scene_objects_split_to_memory(&[node_id], &[], true)
        .unwrap();
    assert_eq!(sum.failed, 1);
    assert_eq!(sum.exported, 0);

    // 2. Progressive morph overshoot 0 -> 150 across [50, 100] inserts BOTH 50 AND 100 crossings (4 keys total!)
    let mut blend_tracks = HashMap::new();
    blend_tracks.insert(
        "Smile".to_string(),
        vec![
            AnimKeyF32 { time: 0.0, value: 0.0 },
            AnimKeyF32 { time: 1.5, value: 150.0 },
        ],
    );
    let model = ImportedModel {
        root_frame: ImportedFrame {
            node_id: 1,
            transform_key: None,
            name: "Root".into(),
            path: "Root".into(),
            local_position: Vector3::ZERO,
            local_rotation: Quaternion::IDENTITY,
            local_scale: Vector3::ONE,
            children: vec![],
        },
        meshes: vec![ImportedMesh {
            node_id: 1,
            path: "Root".into(),
            vertices: vec![
                ImportedVertex {
                    position: Vector3::ZERO,
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
                ImportedVertex {
                    position: Vector3::new(1.0, 0.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
                ImportedVertex {
                    position: Vector3::new(0.0, 1.0, 0.0),
                    normal: Vector3::new(0.0, 0.0, 1.0),
                    tangent: Vector4::ZERO,
                    color: Color::new(1.0, 1.0, 1.0, 1.0),
                    uvs: vec![],
                    bone_indices: [0; 4],
                    weights: [0.0; 4],
                },
            ],
            submeshes: vec![ImportedSubmesh {
                material_index: None,
                material_name: None,
                indices: vec![0, 1, 2],
            }],
            bones: vec![],
            morphs: vec![ImportedMorphChannel {
                name: "Smile".into(),
                keyframes: vec![
                    ImportedMorphKeyframe {
                        weight: 50.0,
                        has_normals: false,
                        vertices: vec![],
                    },
                    ImportedMorphKeyframe {
                        weight: 100.0,
                        has_normals: false,
                        vertices: vec![],
                    },
                ],
            }],
            has_normal: true,
            has_uv: [false; 8],
            has_tangent: false,
            has_color: false,
        }],
        materials: vec![],
        textures: vec![],
        animations: vec![ImportedAnimation {
            name: "Overshoot".into(),
            sample_rate: 30.0,
            tracks: vec![ImportedAnimationTrack {
                node_id: Some(1),
                path: "Root".into(),
                translations: vec![],
                rotations: vec![],
                scalings: vec![],
                blend_shapes: blend_tracks,
            }],
        }],
    };
    let sink = MemorySink::new();
    export_glb_with_sink_opts(&model, Path::new("over.glb"), Path::new(""), &sink).unwrap();
    let (json, _) = parse_glb(&sink.into_files()["over.glb"]);
    let in_acc = json["animations"][0]["samplers"][0]["input"].as_u64().unwrap() as usize;
    assert_eq!(json["accessors"][in_acc]["count"], 4, "must insert both t=0.5 (50) and t=1.0 (100) crossings");
}

#[test]
fn pass4_p1_first_merged_subtree_isolates_unresolved_bones_in_fbx_and_glb() {
    use assetstudio_core::classes::mesh::{
        BlendShapeData, BoneWeights4, CompressedMesh, Mesh, SubMesh, VertexData,
    };
    use assetstudio_core::classes::renderer::{RendererData, SkinnedMeshRenderer};
    use assetstudio_core::classes::scene::{GameObject, Transform};
    use assetstudio_core::classes::container::StreamingInfo;
    use assetstudio_core::classes::{PPtr, ParsedObject};
    use assetstudio_core::io::EndianType;
    use assetstudio_core::manager::{GameObjectLinks, LoadedObject};
    use assetstudio_core::math::{AABB, Matrix4x4};
    use assetstudio_core::serialized::ObjectInfo;
    use assetstudio_core::unity_version::UnityVersion;
    use assetstudio_export::model::ModelConverter;

    // Load a dummy empty SerializedFile so file_index 0 exists for PPtr resolution.
    let sf = build_serialized_file_v22("2022.3.20f1", &[], &[]);
    let mut mgr = AssetsManager::new();
    mgr.load_from_memory("merge_bones.assets".into(), sf).unwrap();

    let insert_obj = |mgr: &mut AssetsManager,
                      path_id: i64,
                      class_type: ClassIDType,
                      parsed: ParsedObject| {
        let key = ObjectKey {
            file_index: 0,
            path_id,
        };
        mgr.objects.insert(
            key,
            LoadedObject {
                key,
                info: ObjectInfo {
                    byte_start: 0,
                    byte_size: 0,
                    type_id: class_type as i32,
                    class_id: class_type as i32,
                    is_destroyed: 0,
                    stripped: 0,
                    path_id,
                    serialized_type_index: None,
                },
                class_type,
                parsed,
            },
        );
        mgr.object_order.push(key);
        key
    };

    let make_skinned_mesh = |name: &str| Mesh {
        name: name.to_string(),
        sub_meshes: vec![SubMesh {
            first_byte: 0,
            index_count: 3,
            topology: 0,
            triangle_count: 1,
            base_vertex: 0,
            first_vertex: 0,
            vertex_count: 3,
            local_aabb: AABB::default(),
        }],
        shapes: BlendShapeData::default(),
        bind_pose: vec![Matrix4x4::IDENTITY],
        bone_name_hashes: vec![],
        root_bone_name_hash: 0,
        mesh_compression: 0,
        use_16bit_indices: true,
        index_buffer: vec![0, 1, 2],
        vertex_count: 3,
        vertices: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        skin: vec![
            BoneWeights4 {
                weight: [1.0, 0.0, 0.0, 0.0],
                bone_index: [0, 0, 0, 0],
            };
            3
        ],
        normals: vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
        colors: vec![],
        uvs: Default::default(),
        tangents: vec![],
        vertex_data: VertexData::default(),
        compressed_mesh: CompressedMesh::default(),
        local_aabb: AABB::default(),
        stream_data: StreamingInfo::default(),
        external_vertex_data: None,
        version: UnityVersion::parse("2022.3.20f1").unwrap(),
        endian: EndianType::LittleEndian,
        processed: true,
    };

    // Subtree 0: CharA (NO Hips child!). Its SkinnedMeshRenderer references a bone that resolves
    // to CharB's Hips path "Char/Hips" (outside Subtree 0) — previously when Subtree 0 was processed
    // first, self.subtrees.len() was 1 so isolate_subtree was false and its bone kept path "Char/Hips",
    // which later cross-bound to Subtree 1's "Char/Hips" in FBX & GLB!
    let go_a = insert_obj(
        &mut mgr,
        100,
        ClassIDType::GameObject,
        ParsedObject::GameObject(GameObject {
            components: vec![
                PPtr { file_id: 0, path_id: 101 },
                PPtr { file_id: 0, path_id: 102 },
            ],
            layer: 0,
            name: "Char".into(),
        }),
    );
    let tr_a = insert_obj(
        &mut mgr,
        101,
        ClassIDType::Transform,
        ParsedObject::Transform(Transform {
            game_object: PPtr { file_id: 0, path_id: 100 },
            local_rotation: Quaternion::IDENTITY,
            local_position: Vector3::ZERO,
            local_scale: Vector3::ONE,
            children: vec![],
            father: PPtr::default(),
        }),
    );
    let _mesh_a = insert_obj(
        &mut mgr,
        103,
        ClassIDType::Mesh,
        ParsedObject::Mesh(make_skinned_mesh("MeshA")),
    );
    let smr_a = insert_obj(
        &mut mgr,
        102,
        ClassIDType::SkinnedMeshRenderer,
        ParsedObject::SkinnedMeshRenderer(SkinnedMeshRenderer {
            renderer: RendererData {
                game_object: PPtr { file_id: 0, path_id: 100 },
                ..Default::default()
            },
            mesh: PPtr { file_id: 0, path_id: 103 },
            // Points to CharB's Hips transform (204) — outside Subtree 0!
            bones: vec![PPtr { file_id: 0, path_id: 204 }],
            blend_shape_weights: vec![],
        }),
    );
    mgr.game_object_links.insert(
        go_a,
        GameObjectLinks {
            transform: Some(tr_a),
            skinned_mesh_renderer: Some(smr_a),
            ..Default::default()
        },
    );

    // Subtree 1: CharB (also named "Char" so its child has path "Char/Hips"!).
    let go_b = insert_obj(
        &mut mgr,
        200,
        ClassIDType::GameObject,
        ParsedObject::GameObject(GameObject {
            components: vec![
                PPtr { file_id: 0, path_id: 201 },
                PPtr { file_id: 0, path_id: 202 },
            ],
            layer: 0,
            name: "Char".into(),
        }),
    );
    let tr_b = insert_obj(
        &mut mgr,
        201,
        ClassIDType::Transform,
        ParsedObject::Transform(Transform {
            game_object: PPtr { file_id: 0, path_id: 200 },
            local_rotation: Quaternion::IDENTITY,
            local_position: Vector3::new(10.0, 0.0, 0.0),
            local_scale: Vector3::ONE,
            children: vec![PPtr { file_id: 0, path_id: 204 }],
            father: PPtr::default(),
        }),
    );
    let go_b_hips = insert_obj(
        &mut mgr,
        203,
        ClassIDType::GameObject,
        ParsedObject::GameObject(GameObject {
            components: vec![PPtr { file_id: 0, path_id: 204 }],
            layer: 0,
            name: "Hips".into(),
        }),
    );
    let tr_b_hips = insert_obj(
        &mut mgr,
        204,
        ClassIDType::Transform,
        ParsedObject::Transform(Transform {
            game_object: PPtr { file_id: 0, path_id: 203 },
            local_rotation: Quaternion::IDENTITY,
            local_position: Vector3::new(0.0, 1.0, 0.0),
            local_scale: Vector3::ONE,
            children: vec![],
            father: PPtr { file_id: 0, path_id: 201 },
        }),
    );
    let _mesh_b = insert_obj(
        &mut mgr,
        205,
        ClassIDType::Mesh,
        ParsedObject::Mesh(make_skinned_mesh("MeshB")),
    );
    let smr_b = insert_obj(
        &mut mgr,
        202,
        ClassIDType::SkinnedMeshRenderer,
        ParsedObject::SkinnedMeshRenderer(SkinnedMeshRenderer {
            renderer: RendererData {
                game_object: PPtr { file_id: 0, path_id: 200 },
                ..Default::default()
            },
            mesh: PPtr { file_id: 0, path_id: 205 },
            bones: vec![PPtr { file_id: 0, path_id: 204 }],
            blend_shape_weights: vec![],
        }),
    );
    mgr.game_object_links.insert(
        go_b,
        GameObjectLinks {
            transform: Some(tr_b),
            skinned_mesh_renderer: Some(smr_b),
            ..Default::default()
        },
    );
    mgr.game_object_links.insert(
        go_b_hips,
        GameObjectLinks {
            transform: Some(tr_b_hips),
            ..Default::default()
        },
    );

    let model = ModelConverter::convert_merged_game_objects(
        &mgr,
        "MergedChars",
        &[go_a, go_b],
        ImageFormat::Png,
        None,
    )
    .unwrap();
    assert_eq!(model.meshes.len(), 2);
    // Mesh 0 (Subtree 0) MUST have isolated unresolved bone — NEVER CharB's bone!
    assert_eq!(model.meshes[0].bones[0].node_id, None);
    assert!(
        model.meshes[0].bones[0]
            .path
            .starts_with("__unresolved_subtree_0/"),
        "first merged subtree must isolate unresolved bone path, got: {}",
        model.meshes[0].bones[0].path
    );
    // Mesh 1 (Subtree 1) MUST bind to its own Hips node!
    assert!(model.meshes[1].bones[0].node_id.is_some());

    // Verify GLB does NOT bind Mesh 0's skin to Mesh 1's Hips joint node!
    let glb_sink = MemorySink::new();
    export_glb_with_sink_opts(&model, Path::new("merged.glb"), Path::new(""), &glb_sink).unwrap();
    let (json, _) = parse_glb(&glb_sink.into_files()["merged.glb"]);
    let skin0_joint = json["skins"][0]["joints"][0].as_u64().unwrap();
    let skin1_joint = json["skins"][1]["joints"][0].as_u64().unwrap();
    assert_ne!(
        skin0_joint, skin1_joint,
        "Subtree 0 unresolved bone must NOT cross-bind to Subtree 1's Hips in GLB"
    );

    // Verify ASCII FBX only creates ONE Cluster (for Subtree 1), NOT a cross-bound Cluster for Subtree 0!
    let mut fbx_settings = FbxSettings::default();
    fbx_settings.fbx_format = 1;
    let fbx_sink = MemorySink::new();
    export_fbx_with_sink_opts(
        &model,
        Path::new("merged.fbx"),
        &fbx_settings,
        true,
        Path::new(""),
        &fbx_sink,
    )
    .unwrap();
    let ascii = String::from_utf8(fbx_sink.into_files()["merged.fbx"].clone()).unwrap();
    let cluster_count = ascii.matches("_Cluster\", \"Cluster\"").count();
    assert_eq!(
        cluster_count, 1,
        "only Subtree 1 should bind a real Cluster; Subtree 0 must not cross-bind to Subtree 1's Hips"
    );
    assert!(
        !ascii.contains("__unresolved_subtree_0"),
        "unresolved Subtree 0 bone must not emit a Cluster in FBX"
    );
}
