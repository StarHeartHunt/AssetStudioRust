use assetstudio_core::archive::bundle_file::archive_flags;
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::TextureFormat;
use assetstudio_core::options::GameSpecificOptions;
use assetstudio_core::{BuildTarget, CompressionType, TuanjieMeshParsingMode, UnityVersion};
use assetstudio_export::{
    AssetGroupOption, AssetListQuery, ExportMode, FilterMode, ImageFormat, PreviewPayload,
    SortColumn, SpriteMaskMode, StudioSession, alphanum_cmp,
};
use std::io::Write;
use std::path::PathBuf;

/// Helper to build an aligned UTF-8 string in Unity little-endian binary format.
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

/// Builds a synthetic Unity 2022.3.20f1 SerializedFile v22 with Texture2D, Sprite, Mesh,
/// GameObject+Transform+MeshFilter+MeshRenderer+Material, TextAsset, AudioClip, AssetBundle, PlayerSettings.
pub fn build_synthetic_serialized_file_2022() -> Vec<u8> {
    let mut obj_blobs: Vec<(i64, i32, Vec<u8>)> = Vec::new();

    // 1. PlayerSettings (path_id = 1, class = 129)
    {
        let mut b = Vec::new();
        b.extend_from_slice(&[0u8; 16]); // productGUID
        b.push(0); // AndroidProfiler
        align4(&mut b);
        b.extend_from_slice(&0i32.to_le_bytes()); // defaultScreenOrientation
        b.extend_from_slice(&0i32.to_le_bytes()); // targetDevice
        b.push(0); // useOnDemandResources
        align4(&mut b);
        b.extend_from_slice(&60i32.to_le_bytes()); // accelerometerFrequency
        write_aligned_string(&mut b, "TestStudio");
        write_aligned_string(&mut b, "AssetStudioDemoGame");
        obj_blobs.push((1, ClassIDType::PlayerSettings as i32, b));
    }

    // 2. TextAsset (path_id = 2, class = 49)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "config.json");
        let content = b"{\"hello\":\"AssetStudioRust\",\"version\":2022}";
        b.extend_from_slice(&(content.len() as i32).to_le_bytes());
        b.extend_from_slice(content);
        align4(&mut b);
        obj_blobs.push((2, ClassIDType::TextAsset as i32, b));
    }

    // 3. Texture2D 4x4 RGBA32 (path_id = 3, class = 28)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "HeroAlbedo");
        // Texture base (2017.3..2023.2): forcedFallbackFormat, downscaleFallback, isAlphaOptional (2020.2+), align4
        b.extend_from_slice(&4i32.to_le_bytes());
        b.push(0);
        b.push(0);
        align4(&mut b);
        // width, height, completeImageSize, mipsStripped
        b.extend_from_slice(&4i32.to_le_bytes());
        b.extend_from_slice(&4i32.to_le_bytes());
        b.extend_from_slice(&(4u32 * 4 * 4).to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        // textureFormat = RGBA32 (4), mipCount = 1, isReadable = true, isPreProcessed = false, ignoreMipmapLimit = false (2022.2+)
        b.extend_from_slice(&(TextureFormat::RGBA32 as i32).to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.push(1);
        b.push(0);
        b.push(0);
        align4(&mut b);
        // m_MipmapLimitGroupName (2022.2+)
        write_aligned_string(&mut b, "");
        // m_StreamingMipmaps (2018.2+), align4, priority
        b.push(0);
        align4(&mut b);
        b.extend_from_slice(&0i32.to_le_bytes());
        // imageCount, textureDimension
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&2i32.to_le_bytes());
        // GLTextureSettings (2017+: filter, aniso, mipBias, wrapU, wrapV, wrapW)
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&0.0f32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        // lightmapFormat, colorSpace
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        // platformBlob (2020.2+)
        b.extend_from_slice(&0i32.to_le_bytes());
        align4(&mut b);
        // image_data (4x4 RGBA gradient)
        let mut pixels = Vec::with_capacity(64);
        for y in 0..4u8 {
            for x in 0..4u8 {
                pixels.extend_from_slice(&[x * 80, y * 80, 200, 255]);
            }
        }
        b.extend_from_slice(&(pixels.len() as i32).to_le_bytes());
        b.extend_from_slice(&pixels);
        obj_blobs.push((3, ClassIDType::Texture2D as i32, b));
    }

    // 4. Sprite referencing Texture2D #3 (path_id = 4, class = 213)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "HeroIcon");
        // m_Rect (0,0,4,4), m_Offset (0,0), m_Border (0,0,0,0), m_PixelsToUnits=100, m_Pivot=(0.5,0.5)
        for f in [0.0f32, 0.0, 4.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100.0, 0.5, 0.5] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&0u32.to_le_bytes()); // m_Extrude
        b.push(0); // m_IsPolygon
        align4(&mut b);
        b.extend_from_slice(&[1u8; 16]); // renderDataKey.guid
        b.extend_from_slice(&42i64.to_le_bytes()); // renderDataKey.id
        b.extend_from_slice(&0i32.to_le_bytes()); // atlasTags
        write_pptr_v5(&mut b, 0, 0); // m_SpriteAtlas
        // SpriteRenderData
        write_pptr_v5(&mut b, 0, 3); // texture -> Texture2D #3
        write_pptr_v5(&mut b, 0, 0); // alphaTexture
        b.extend_from_slice(&0i32.to_le_bytes()); // secondaryTextures
        b.extend_from_slice(&0i32.to_le_bytes()); // subMeshes
        b.extend_from_slice(&0i32.to_le_bytes()); // indexBuffer
        align4(&mut b);
        // VertexData (2018+): vertexCount=0, channels=0, dataSize=0
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        align4(&mut b);
        b.extend_from_slice(&0i32.to_le_bytes()); // bindpose
        // textureRect (0,0,4,4), textureRectOffset (0,0), atlasRectOffset (0,0)
        for f in [0.0f32, 0.0, 4.0, 4.0, 0.0, 0.0, 0.0, 0.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        // settingsRaw: packed=0, packingMode=Rectangle (bit1=1) -> 2
        b.extend_from_slice(&2u32.to_le_bytes());
        // uvTransform (1,0,1,0), downscaleMultiplier=1
        for f in [1.0f32, 0.0, 1.0, 0.0, 1.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        obj_blobs.push((4, ClassIDType::Sprite as i32, b));
    }

    // 5. Mesh: single triangle (path_id = 5, class = 43)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "TestTriangle");
        // SubMeshes (1)
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes()); // firstByte
        b.extend_from_slice(&3u32.to_le_bytes()); // indexCount
        b.extend_from_slice(&0i32.to_le_bytes()); // topology Triangles
        b.extend_from_slice(&0u32.to_le_bytes()); // baseVertex
        b.extend_from_slice(&0u32.to_le_bytes()); // firstVertex
        b.extend_from_slice(&3u32.to_le_bytes()); // vertexCount
        for f in [0.0f32, 0.5, 0.0, 1.0, 1.0, 1.0] {
            b.extend_from_slice(&f.to_le_bytes()); // localAABB
        }
        // BlendShapeData (empty: 4 arrays)
        for _ in 0..4 {
            b.extend_from_slice(&0i32.to_le_bytes());
        }
        // bindPose, boneNameHashes, rootBoneNameHash
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        // bonesAABB (2019+), variableBoneCountWeights (2019+)
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        // meshCompression, isReadable, keepVertices, keepIndices, align4
        b.extend_from_slice(&[0u8, 1, 1, 1]);
        // m_IndexFormat = 0 (16-bit)
        b.extend_from_slice(&0i32.to_le_bytes());
        // m_IndexBuffer: 3 * u16 = 6 bytes + align4
        b.extend_from_slice(&6i32.to_le_bytes());
        for ix in [0u16, 1, 2] {
            b.extend_from_slice(&ix.to_le_bytes());
        }
        align4(&mut b);
        // VertexData (2018+): 3 vertices, 14 channels (ch 0 = pos f32x3, ch 1 = norm f32x3, ch 4 = uv0 f32x2)
        b.extend_from_slice(&3u32.to_le_bytes()); // vertexCount
        b.extend_from_slice(&14i32.to_le_bytes()); // channels count
        for ch in 0..14u8 {
            match ch {
                0 => b.extend_from_slice(&[0, 0, 0, 3]),  // stream 0, off 0, Float, dim 3
                1 => b.extend_from_slice(&[0, 12, 0, 3]), // stream 0, off 12, Float, dim 3
                4 => b.extend_from_slice(&[0, 24, 0, 2]), // stream 0, off 24, Float, dim 2
                _ => b.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
        // Vertex data buffer: 3 vertices * 32 bytes = 96 bytes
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
        // CompressedMesh (v >= 5: 7 PackedFloatVector? wait: vertices, uv, normals, tangents, weights, normalSigns, tangentSigns, floatColors, boneIndices, triangles + uvInfo)
        let write_empty_pfv = |out: &mut Vec<u8>| {
            out.extend_from_slice(&0u32.to_le_bytes()); // numItems
            out.extend_from_slice(&0.0f32.to_le_bytes()); // range
            out.extend_from_slice(&0.0f32.to_le_bytes()); // start
            out.extend_from_slice(&0i32.to_le_bytes()); // data len
            out.push(0); // bitSize
            align4(out);
        };
        let write_empty_piv = |out: &mut Vec<u8>| {
            out.extend_from_slice(&0u32.to_le_bytes()); // numItems
            out.extend_from_slice(&0i32.to_le_bytes()); // data len
            out.push(0); // bitSize
            align4(out);
        };
        write_empty_pfv(&mut b); // vertices
        write_empty_pfv(&mut b); // uv
        write_empty_pfv(&mut b); // normals
        write_empty_pfv(&mut b); // tangents
        write_empty_piv(&mut b); // weights
        write_empty_piv(&mut b); // normalSigns
        write_empty_piv(&mut b); // tangentSigns
        write_empty_pfv(&mut b); // floatColors
        write_empty_piv(&mut b); // boneIndices
        write_empty_piv(&mut b); // triangles
        b.extend_from_slice(&0u32.to_le_bytes()); // m_UVInfo
        // m_LocalAABB
        for f in [0.5f32, 0.5, 0.0, 0.5, 0.5, 0.1] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&0i32.to_le_bytes()); // meshUsageFlags
        b.extend_from_slice(&0i32.to_le_bytes()); // cookingOptions (2022.1+)
        b.extend_from_slice(&0i32.to_le_bytes()); // bakedConvex
        b.extend_from_slice(&0i32.to_le_bytes()); // bakedTriangle
        b.extend_from_slice(&1.0f32.to_le_bytes()); // meshMetrics[0]
        b.extend_from_slice(&1.0f32.to_le_bytes()); // meshMetrics[1]
        // StreamingInfo (2020+: u64 offset, u32 size, string path)
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        write_aligned_string(&mut b, "");
        obj_blobs.push((5, ClassIDType::Mesh as i32, b));
    }

    // 6. Material (path_id = 6, class = 21) referencing Texture2D #3
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "HeroMat");
        write_pptr_v5(&mut b, 0, 0); // shader
        b.extend_from_slice(&0i32.to_le_bytes()); // validKeywords (2021.2.18+)
        b.extend_from_slice(&0i32.to_le_bytes()); // invalidKeywords
        b.extend_from_slice(&0u32.to_le_bytes()); // lightmapFlags
        b.push(0); // enableInstancingVariants
        align4(&mut b);
        b.extend_from_slice(&(-1i32).to_le_bytes()); // customRenderQueue
        b.extend_from_slice(&0i32.to_le_bytes()); // stringTagMap
        b.extend_from_slice(&0i32.to_le_bytes()); // disabledShaderPasses
        // UnityPropertySheet
        b.extend_from_slice(&1i32.to_le_bytes()); // texEnvs = 1
        write_aligned_string(&mut b, "_MainTex");
        write_pptr_v5(&mut b, 0, 3);
        for f in [1.0f32, 1.0, 0.0, 0.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&0i32.to_le_bytes()); // ints (2021+)
        b.extend_from_slice(&0i32.to_le_bytes()); // floats
        b.extend_from_slice(&1i32.to_le_bytes()); // colors
        write_aligned_string(&mut b, "_Color");
        for f in [1.0f32, 0.5, 0.25, 1.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        obj_blobs.push((6, ClassIDType::Material as i32, b));
    }

    // 7. GameObject (path_id = 10, class = 1) owning Transform(11), MeshFilter(12), MeshRenderer(13)
    {
        let mut b = Vec::new();
        b.extend_from_slice(&3i32.to_le_bytes());
        write_pptr_v5(&mut b, 0, 11);
        write_pptr_v5(&mut b, 0, 12);
        write_pptr_v5(&mut b, 0, 13);
        b.extend_from_slice(&0i32.to_le_bytes()); // layer
        write_aligned_string(&mut b, "HeroRoot");
        obj_blobs.push((10, ClassIDType::GameObject as i32, b));
    }

    // 8. Transform (path_id = 11, class = 4)
    {
        let mut b = Vec::new();
        write_pptr_v5(&mut b, 0, 10); // gameObject
        for f in [0.0f32, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0, 1.0, 1.0, 1.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&0i32.to_le_bytes()); // children
        write_pptr_v5(&mut b, 0, 0); // father
        obj_blobs.push((11, ClassIDType::Transform as i32, b));
    }

    // 9. MeshFilter (path_id = 12, class = 33)
    {
        let mut b = Vec::new();
        write_pptr_v5(&mut b, 0, 10);
        write_pptr_v5(&mut b, 0, 5);
        obj_blobs.push((12, ClassIDType::MeshFilter as i32, b));
    }

    // 10. MeshRenderer (path_id = 13, class = 23)
    {
        let mut b = Vec::new();
        write_pptr_v5(&mut b, 0, 10); // gameObject
        // 5.4..2023.1 bytes: enabled, cast, recv, dynOcc, staticShadow(2021+), motion, lightProbe, reflProbe, rtMode(2019.3+), rtProc(2020+)
        b.extend_from_slice(&[1, 1, 1, 1, 0, 1, 1, 1, 0, 0]);
        align4(&mut b);
        b.extend_from_slice(&1u32.to_le_bytes()); // renderingLayerMask
        b.extend_from_slice(&0i32.to_le_bytes()); // rendererPriority
        b.extend_from_slice(&65535u16.to_le_bytes()); // lightmapIndex
        b.extend_from_slice(&65535u16.to_le_bytes()); // lightmapIndexDynamic
        for _ in 0..8 {
            b.extend_from_slice(&0.0f32.to_le_bytes()); // tiling offsets
        }
        b.extend_from_slice(&1i32.to_le_bytes()); // materials = 1
        write_pptr_v5(&mut b, 0, 6);
        b.extend_from_slice(&0u16.to_le_bytes()); // staticBatchInfo
        b.extend_from_slice(&0u16.to_le_bytes());
        write_pptr_v5(&mut b, 0, 0); // staticBatchRoot
        write_pptr_v5(&mut b, 0, 0); // probeAnchor
        write_pptr_v5(&mut b, 0, 0); // lightProbeVolumeOverride
        b.extend_from_slice(&0i32.to_le_bytes()); // sortingLayerID
        b.extend_from_slice(&0i16.to_le_bytes()); // sortingLayer
        b.extend_from_slice(&0i16.to_le_bytes()); // sortingOrder
        align4(&mut b);
        obj_blobs.push((13, ClassIDType::MeshRenderer as i32, b));
    }

    // 11. AudioClip with valid embedded RIFF WAV (path_id = 14, class = 83)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "BeepSFX");
        let wav = assetstudio_export::audio::build_wav_header_and_data(
            &[0u8; 400],
            1,
            1,
            22050,
            16,
        );
        b.extend_from_slice(&0i32.to_le_bytes()); // loadType
        b.extend_from_slice(&1i32.to_le_bytes()); // channels
        b.extend_from_slice(&22050i32.to_le_bytes()); // frequency
        b.extend_from_slice(&16i32.to_le_bytes()); // bitsPerSample
        b.extend_from_slice(&0.01f32.to_le_bytes()); // length
        b.push(0); // isTrackerFormat
        align4(&mut b);
        b.extend_from_slice(&0i32.to_le_bytes()); // subsoundIndex
        b.extend_from_slice(&[1, 0, 0]); // preload, background, legacy3D
        align4(&mut b);
        write_aligned_string(&mut b, ""); // m_Source (inline!)
        b.extend_from_slice(&0i64.to_le_bytes()); // m_Offset
        b.extend_from_slice(&(wav.len() as i64).to_le_bytes()); // m_Size
        b.extend_from_slice(&0i32.to_le_bytes()); // compressionFormat = PCM
        b.extend_from_slice(&wav);
        obj_blobs.push((14, ClassIDType::AudioClip as i32, b));
    }

    // 12. AssetBundle mapping containers (path_id = 15, class = 142)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "hero_bundle");
        b.extend_from_slice(&0i32.to_le_bytes()); // preloadTable
        b.extend_from_slice(&4i32.to_le_bytes()); // container entries
        for (path, pid) in [
            ("assets/textures/hero_albedo.png", 3i64),
            ("assets/sprites/hero_icon.png", 4),
            ("assets/config/config.json", 2),
            ("assets/audio/beep.wav", 14),
        ] {
            write_aligned_string(&mut b, path);
            b.extend_from_slice(&0i32.to_le_bytes());
            b.extend_from_slice(&1i32.to_le_bytes());
            write_pptr_v5(&mut b, 0, pid);
        }
        // mainAsset
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        write_pptr_v5(&mut b, 0, 0);
        b.extend_from_slice(&1u32.to_le_bytes()); // runtimeCompatibility
        write_aligned_string(&mut b, "hero_bundle");
        b.extend_from_slice(&0i32.to_le_bytes()); // dependencies
        b.push(0); // isStreamedSceneAssetBundle
        obj_blobs.push((15, ClassIDType::AssetBundle as i32, b));
    }

    // Collect distinct class IDs for m_Types (with embedded TypeTree for TextAsset!)
    let mut class_ids: Vec<i32> = Vec::new();
    for (_, cid, _) in &obj_blobs {
        if !class_ids.contains(cid) {
            class_ids.push(*cid);
        }
    }

    // Build metadata (LittleEndian)
    let mut meta = Vec::new();
    meta.extend_from_slice(b"2022.3.20f1\0");
    meta.extend_from_slice(&(BuildTarget::StandaloneWindows64 as i32).to_le_bytes());
    meta.push(1); // enableTypeTree = true

    meta.extend_from_slice(&(class_ids.len() as i32).to_le_bytes());
    for &cid in &class_ids {
        meta.extend_from_slice(&cid.to_le_bytes());
        meta.push(0); // isStrippedType
        meta.extend_from_slice(&(-1i16).to_le_bytes()); // scriptTypeIndex
        meta.extend_from_slice(&[0u8; 16]); // oldTypeHash

        if cid == ClassIDType::TextAsset as i32 {
            // Blob TypeTree for TextAsset (m_Name + m_Script) using CommonString offsets!
            // Nodes: 0: TextAsset Base, 1: string m_Name, 2: Array Array, 3: int size, 4: char data,
            //        5: string m_Script, 6: Array Array, 7: int size, 8: char data
            let str_buf = b"m_Script\0";
            meta.extend_from_slice(&9i32.to_le_bytes());
            meta.extend_from_slice(&(str_buf.len() as i32).to_le_bytes());
            let push_tt_node = |m: &mut Vec<u8>, lvl: u8, tf: u8, toff: u32, noff: u32, sz: i32, idx: i32, mf: i32| {
                m.extend_from_slice(&1u16.to_le_bytes()); // version
                m.push(lvl);
                m.push(tf);
                m.extend_from_slice(&toff.to_le_bytes());
                m.extend_from_slice(&noff.to_le_bytes());
                m.extend_from_slice(&sz.to_le_bytes());
                m.extend_from_slice(&idx.to_le_bytes());
                m.extend_from_slice(&mf.to_le_bytes());
                m.extend_from_slice(&0u64.to_le_bytes()); // refTypeHash (v19+)
            };
            push_tt_node(&mut meta, 0, 0, 0x8000_0000 | 847, 0x8000_0000 | 55, -1, 0, 0);
            push_tt_node(&mut meta, 1, 0, 0x8000_0000 | 840, 0x8000_0000 | 427, -1, 1, 0);
            push_tt_node(&mut meta, 2, 1, 0x8000_0000 | 49, 0x8000_0000 | 49, -1, 2, 0x4000);
            push_tt_node(&mut meta, 3, 0, 0x8000_0000 | 222, 0x8000_0000 | 795, 4, 3, 0);
            push_tt_node(&mut meta, 3, 0, 0x8000_0000 | 81, 0x8000_0000 | 106, 1, 4, 0);
            push_tt_node(&mut meta, 1, 0, 0x8000_0000 | 840, 0, -1, 5, 0);
            push_tt_node(&mut meta, 2, 1, 0x8000_0000 | 49, 0x8000_0000 | 49, -1, 6, 0x4000);
            push_tt_node(&mut meta, 3, 0, 0x8000_0000 | 222, 0x8000_0000 | 795, 4, 7, 0);
            push_tt_node(&mut meta, 3, 0, 0x8000_0000 | 81, 0x8000_0000 | 106, 1, 8, 0);
            meta.extend_from_slice(str_buf);
        } else {
            meta.extend_from_slice(&0i32.to_le_bytes()); // 0 nodes
            meta.extend_from_slice(&0i32.to_le_bytes()); // 0 strbuf
        }
        meta.extend_from_slice(&0i32.to_le_bytes()); // typeDependencies (v21+)
    }

    // Object table + payload data
    let mut obj_data = Vec::new();
    meta.extend_from_slice(&(obj_blobs.len() as i32).to_le_bytes());
    for (path_id, cid, blob) in &obj_blobs {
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
        meta.extend_from_slice(&byte_start.to_le_bytes()); // v22 i64
        meta.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        meta.extend_from_slice(&type_idx.to_le_bytes());
    }

    meta.extend_from_slice(&0i32.to_le_bytes()); // scriptTypes
    meta.extend_from_slice(&0i32.to_le_bytes()); // externals
    meta.extend_from_slice(&0i32.to_le_bytes()); // refTypes
    meta.push(0); // userInformation ""

    let header_len = 48usize;
    let mut data_offset = header_len + meta.len();
    while data_offset % 16 != 0 {
        data_offset += 1;
    }
    let total_size = data_offset + obj_data.len();

    let mut file = Vec::with_capacity(total_size);
    // Big-endian v22 header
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
    assert_eq!(file.len(), total_size);
    file
}

/// Wraps a SerializedFile inside an LZ4-compressed UnityFS v7 bundle (optionally with fake header or BlocksInfoAtTheEnd).
pub fn build_unityfs_bundle(
    entry_name: &str,
    entry_bytes: &[u8],
    blocks_info_at_end: bool,
    fake_header_prefix: &[u8],
) -> Vec<u8> {
    let comp_block = lz4_flex::block::compress(entry_bytes);

    let mut bi = Vec::new();
    bi.extend_from_slice(&[0u8; 16]); // hash
    bi.extend_from_slice(&1i32.to_be_bytes()); // 1 block
    bi.extend_from_slice(&(entry_bytes.len() as u32).to_be_bytes());
    bi.extend_from_slice(&(comp_block.len() as u32).to_be_bytes());
    bi.extend_from_slice(&2u16.to_be_bytes()); // LZ4
    bi.extend_from_slice(&1i32.to_be_bytes()); // 1 node
    bi.extend_from_slice(&0i64.to_be_bytes()); // offset
    bi.extend_from_slice(&(entry_bytes.len() as i64).to_be_bytes());
    bi.extend_from_slice(&4u32.to_be_bytes()); // flags
    bi.extend_from_slice(entry_name.as_bytes());
    bi.push(0);

    let comp_bi = lz4_flex::block::compress(&bi);
    let mut flags: u32 = 2 | archive_flags::BLOCKS_AND_DIRECTORY_INFO_COMBINED;
    if blocks_info_at_end {
        flags |= archive_flags::BLOCKS_INFO_AT_THE_END;
    }

    let mut bundle = Vec::new();
    bundle.extend_from_slice(b"UnityFS\0");
    bundle.extend_from_slice(&7u32.to_be_bytes());
    bundle.extend_from_slice(b"5.x.x\0");
    bundle.extend_from_slice(b"2022.3.20f1\0");
    let size_pos = bundle.len();
    bundle.extend_from_slice(&0i64.to_be_bytes()); // placeholder size
    bundle.extend_from_slice(&(comp_bi.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&(bi.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&flags.to_be_bytes());
    // v7 aligns to 16 before blocksInfo
    while bundle.len() % 16 != 0 {
        bundle.push(0);
    }

    if blocks_info_at_end {
        bundle.extend_from_slice(&comp_block);
        bundle.extend_from_slice(&comp_bi);
    } else {
        bundle.extend_from_slice(&comp_bi);
        bundle.extend_from_slice(&comp_block);
    }

    let total_bundle_len = bundle.len() as i64;
    bundle[size_pos..size_pos + 8].copy_from_slice(&total_bundle_len.to_be_bytes());

    let mut out = Vec::new();
    out.extend_from_slice(fake_header_prefix);
    out.extend_from_slice(&bundle);
    out
}

#[test]
fn test_unity_version_and_tuanjie_comparisons() {
    let v = UnityVersion::parse("2022.3.62t8").unwrap();
    assert!(v.is_tuanjie());
    assert!(v.ge_tuple4(2022, 3, 62, 8));
    assert!(v.lt_tuple4(2022, 3, 62, 9));

    let v6 = UnityVersion::parse("6000.7.0b2").unwrap();
    assert!(v6.is_beta());
    assert!(!v6.is_tuanjie());
    assert!(v6.ge_tuple2(6000, 7));

    assert_eq!(alphanum_cmp("tex_2", "tex_10"), std::cmp::Ordering::Less);
    assert_eq!(alphanum_cmp("Hero10", "Hero2"), std::cmp::Ordering::Greater);
}

#[test]
fn test_asmo_options_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.asmo");
    let mut opts = GameSpecificOptions::default();
    opts.custom_unity_version = Some(UnityVersion::parse("2022.3.2f1").unwrap());
    opts.bundles.custom_block_compression = CompressionType::Zstd;
    opts.meshes.tuanjie_mesh_parsing_mode = TuanjieMeshParsingMode::Tuanjie;
    opts.save_asmo(&path).unwrap();

    let loaded = GameSpecificOptions::load_asmo(&path).unwrap();
    assert_eq!(
        loaded.custom_unity_version.unwrap().full_version,
        "2022.3.2f1"
    );
    assert_eq!(loaded.bundles.custom_block_compression, CompressionType::Zstd);
    assert_eq!(
        loaded.meshes.tuanjie_mesh_parsing_mode,
        TuanjieMeshParsingMode::Tuanjie
    );
}

#[test]
fn test_full_unityfs_bundle_pipeline_previews_and_exports() {
    let sf_bytes = build_synthetic_serialized_file_2022();
    let bundle_bytes = build_unityfs_bundle("CAB-hero1234", &sf_bytes, false, b"");

    let tmp = tempfile::tempdir().unwrap();
    let bundle_path = tmp.path().join("hero.bundle");
    std::fs::write(&bundle_path, &bundle_bytes).unwrap();

    let mut session = StudioSession::new();
    let overview = session.load_paths(&[bundle_path.clone()]).unwrap();
    assert_eq!(overview.product_name, "AssetStudioDemoGame");
    assert_eq!(overview.unity_version, "2022.3.20f1");
    assert_eq!(overview.target_platform, "StandaloneWindows64");
    assert_eq!(overview.file_count, 1);
    assert!(overview.asset_count >= 5);

    // Verify Scene Hierarchy contains HeroRoot with mesh flag
    assert!(
        session
            .scene_nodes
            .iter()
            .any(|n| n.name == "HeroRoot" && n.has_mesh)
    );

    // Verify filtering & sorting
    let q = AssetListQuery {
        search_text: "hero".into(),
        filter_mode: FilterMode::Include,
        selected_types: vec![],
        sort_column: Some(SortColumn::Name),
        reverse_sort: false,
    };
    let matches = session.query_assets(&q).unwrap();
    assert!(matches.len() >= 2);

    // Verify previews for Texture2D, Sprite, Mesh, TextAsset, AudioClip
    for item in &session.assets {
        let prev = session
            .get_asset_preview(item.id, [true, true, true, true], true, true, SpriteMaskMode::Preview)
            .unwrap();
        match item.type_string.as_str() {
            "Texture2D" => match prev {
                PreviewPayload::Image { width, height, .. } => {
                    assert_eq!((width, height), (4, 4));
                }
                other => panic!("expected Image for Texture2D, got {other:?}"),
            },
            "Sprite" => match prev {
                PreviewPayload::Image {
                    width,
                    height,
                    is_sprite,
                    ..
                } => {
                    assert!(is_sprite);
                    assert_eq!((width, height), (6, 6)); // 4x4 + 2px preview border!
                }
                other => panic!("expected Image for Sprite, got {other:?}"),
            },
            "Mesh" => match prev {
                PreviewPayload::Mesh { mesh, .. } => {
                    assert_eq!(mesh.vertex_count, 3);
                    assert_eq!(mesh.triangle_count, 1);
                }
                other => panic!("expected Mesh preview, got {other:?}"),
            },
            "TextAsset" => {
                match prev {
                    PreviewPayload::Text { content, .. } => {
                        assert!(content.contains("AssetStudioRust"));
                    }
                    other => panic!("expected Text preview, got {other:?}"),
                }
                // Verify TypeTree text & JSON dump on TextAsset
                let dump_txt = session.get_asset_dump_text(item.id).unwrap();
                assert!(dump_txt.contains("m_Name = \"config.json\""));
                let dump_json = session.get_asset_dump_json(item.id).unwrap();
                assert_eq!(dump_json["m_Name"], "config.json");
            }
            "AudioClip" => match prev {
                PreviewPayload::Audio { mime_type, info, .. } => {
                    assert_eq!(mime_type, "audio/wav");
                    assert_eq!(info.sample_rate, 22050);
                }
                other => panic!("expected Audio preview, got {other:?}"),
            },
            _ => {}
        }
    }

    // Export ALL assets (Convert, Raw, Dump, JsonDump, XML, Split FBX Binary & ASCII, GLB)
    let out_dir = tmp.path().join("exports");
    let all_ids: Vec<usize> = (0..session.assets.len()).collect();
    session.export_options.image_format = ImageFormat::Png;
    session.export_options.asset_group_option = AssetGroupOption::TypeName;
    let sum = session
        .export_by_ids(&all_ids, &out_dir, ExportMode::Convert)
        .unwrap();
    assert_eq!(sum.failed, 0, "export errors: {:?}", sum.errors);
    assert!(sum.exported >= 5);
    assert!(out_dir.join("Texture2D/HeroAlbedo.png").is_file());
    assert!(out_dir.join("Sprite/HeroIcon.png").is_file());
    assert!(out_dir.join("Mesh/TestTriangle.obj").is_file());
    assert!(out_dir.join("TextAsset/config.json").is_file());
    assert!(out_dir.join("AudioClip/BeepSFX.wav").is_file());

    // XML export
    let xml_path = out_dir.join("assets.xml");
    session.export_xml_by_ids(&all_ids, &xml_path).unwrap();
    let xml_str = std::fs::read_to_string(&xml_path).unwrap();
    assert!(xml_str.contains("HeroAlbedo"));
    assert!(xml_str.contains("assets/textures/hero_albedo.png"));

    // Split FBX Binary export
    let fbx_dir = tmp.path().join("fbx_bin");
    session.export_options.fbx_settings.fbx_format = 0;
    let fbx_sum = session.export_all_scene_objects_split(&fbx_dir, false).unwrap();
    assert_eq!(fbx_sum.exported, 1);
    let fbx_bytes = std::fs::read(fbx_dir.join("HeroRoot/HeroRoot.fbx")).unwrap();
    assert!(fbx_bytes.starts_with(b"Kaydara FBX Binary"));

    // Split FBX ASCII export
    let fbx_ascii_dir = tmp.path().join("fbx_ascii");
    session.export_options.fbx_settings.fbx_format = 1;
    let _ = session
        .export_all_scene_objects_split(&fbx_ascii_dir, false)
        .unwrap();
    let fbx_ascii = std::fs::read_to_string(fbx_ascii_dir.join("HeroRoot/HeroRoot.fbx")).unwrap();
    assert!(fbx_ascii.contains("; FBX 7.4.0 project file"));
    assert!(fbx_ascii.contains("HeroRoot"));

    // GLB export
    let glb_dir = tmp.path().join("glb_out");
    let glb_sum = session.export_all_scene_objects_split(&glb_dir, true).unwrap();
    assert_eq!(glb_sum.exported, 1);
    let glb_bytes = std::fs::read(glb_dir.join("HeroRoot/HeroRoot.glb")).unwrap();
    assert!(glb_bytes.starts_with(b"glTF"));
}

#[test]
fn test_fake_header_blocks_at_end_and_gzip_bundles() {
    let sf_bytes = build_synthetic_serialized_file_2022();

    // 1. BlocksInfoAtTheEnd + fake header prefix
    let fake_bundle = build_unityfs_bundle("CAB-fakeend", &sf_bytes, true, b"FAKE_GAME_HEADER_123456");
    let mut s1 = StudioSession::new();
    let o1 = s1.load_from_memory("fake.bundle".into(), fake_bundle).unwrap();
    assert_eq!(o1.unity_version, "2022.3.20f1");
    assert!(o1.asset_count >= 5);

    // 2. GZip-wrapped SerializedFile
    let mut gz_enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz_enc.write_all(&sf_bytes).unwrap();
    let gz_bytes = gz_enc.finish().unwrap();
    let mut s2 = StudioSession::new();
    let o2 = s2.load_from_memory("data.assets.gz".into(), gz_bytes).unwrap();
    assert_eq!(o2.product_name, "AssetStudioDemoGame");

    // 3. Extract archive file to disk
    let tmp = tempfile::tempdir().unwrap();
    let bundle_path = tmp.path().join("pack.bundle");
    std::fs::write(
        &bundle_path,
        build_unityfs_bundle("CAB-extract", &sf_bytes, false, b""),
    )
    .unwrap();
    let unpacked_dir = tmp.path().join("unpacked");
    let extracted = s2
        .manager
        .extract_archive_file(&bundle_path, &unpacked_dir)
        .unwrap();
    assert_eq!(extracted, 1);
    assert!(unpacked_dir.join("CAB-extract").is_file());
    let _ = PathBuf::from("done");
}

#[test]
fn test_wasm_in_memory_pipeline_and_zip_exports() {
    let sf_bytes = build_synthetic_serialized_file_2022();
    let bundle_bytes = build_unityfs_bundle("CAB-wasm", &sf_bytes, false, b"");

    // 1. Test .asmo bytes roundtrip + multi-file split merging in memory
    let mut gopts = GameSpecificOptions::default();
    gopts.custom_unity_version = Some(UnityVersion::parse("2022.3.20f1").unwrap());
    let asmo_bytes = gopts.to_asmo_bytes().unwrap();
    let parsed_opts = GameSpecificOptions::load_asmo_bytes(&asmo_bytes).unwrap();
    assert_eq!(
        parsed_opts.custom_unity_version.as_ref().map(|v| v.full_version.as_str()),
        Some("2022.3.20f1")
    );

    let mid = bundle_bytes.len() / 2;
    let mut session = StudioSession::new();
    let ov = session
        .load_from_memory_files(vec![
            ("preset.asmo".into(), asmo_bytes),
            ("game.bundle.split1".into(), bundle_bytes[mid..].to_vec()),
            ("game.bundle.split0".into(), bundle_bytes[..mid].to_vec()),
        ])
        .unwrap();
    assert_eq!(ov.product_name, "AssetStudioDemoGame");
    assert_eq!(ov.unity_version, "2022.3.20f1");
    assert!(ov.asset_count >= 5);

    // 2. Test in-memory convert export + ZIP packing
    let all_ids: Vec<usize> = (0..session.assets.len()).collect();
    let (sum, files) = session
        .export_by_ids_to_memory(&all_ids, ExportMode::Convert)
        .unwrap();
    assert_eq!(sum.failed, 0, "in-memory export errors: {:?}", sum.errors);
    assert!(files.contains_key("Texture2D/HeroAlbedo.png"));
    assert!(files.contains_key("Sprite/HeroIcon.png"));
    assert!(files.contains_key("Mesh/TestTriangle.obj"));
    assert!(files.contains_key("TextAsset/config.json"));
    assert!(files.contains_key("AudioClip/BeepSFX.wav"));

    let zip_bytes = assetstudio_export::pack_files_to_zip(&files).unwrap();
    assert!(zip_bytes.starts_with(b"PK\x03\x04"));

    // 3. Test in-memory GLB & FBX split export
    let (glb_sum, glb_files) = session
        .export_all_scene_objects_split_to_memory(true)
        .unwrap();
    assert_eq!(glb_sum.exported, 1);
    assert!(glb_files["HeroRoot/HeroRoot.glb"].starts_with(b"glTF"));

    let (fbx_sum, fbx_files) = session
        .export_all_scene_objects_split_to_memory(false)
        .unwrap();
    assert_eq!(fbx_sum.exported, 1);
    assert!(fbx_files["HeroRoot/HeroRoot.fbx"].starts_with(b"Kaydara FBX Binary"));

    // 4. Test in-memory XML string & archive extraction
    let xml = session.export_xml_by_ids_to_string(&all_ids, "assets.xml");
    assert!(xml.contains("HeroAlbedo"));
    let extracted = session
        .manager
        .extract_archive_bytes("game.bundle", bundle_bytes)
        .unwrap();
    assert_eq!(extracted.len(), 1);
    assert_eq!(extracted[0].0, "CAB-wasm");
}
