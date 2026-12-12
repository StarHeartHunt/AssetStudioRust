//! Small wire-format fixtures. Offsets, byte order and object layouts are
//! written here independently of the readers being exercised.
use assetstudio_core::classes::packed::{PackedFloatVector, PackedQuatVector};
use assetstudio_core::classes::{Texture2D, TextureFormat};
use assetstudio_core::io::resource_reader::{ResourceData, ResourceRegistry};
use assetstudio_core::logger::NullLogger;
use assetstudio_core::typetree::helper::{read_type_string, read_type_value};
use assetstudio_core::{
    AssetsManager, BuildTarget, ByteSource, CompressionType, EndianReader, EndianType, FileReader,
    FileType, ParsedObject, SerializedFile, TypeTree, TypeTreeNode, UnityVersion,
};
use assetstudio_export::texture::{ImageFormat, decode_texture2d, encode_image};
use base64::Engine;

fn ints(out: &mut Vec<u8>, words: &[i32]) {
    for word in words {
        out.extend(word.to_le_bytes());
    }
}

fn align(out: &mut Vec<u8>, n: usize) {
    out.resize(out.len().next_multiple_of(n), 0);
}

fn string(out: &mut Vec<u8>, s: &str) {
    ints(out, &[s.len() as i32]);
    out.extend(s.as_bytes());
    align(out, 4);
}

fn cstring(out: &mut Vec<u8>, s: &str) {
    out.extend(s.as_bytes());
    out.push(0);
}

fn pptr(out: &mut Vec<u8>, id: i64) {
    ints(out, &[0]);
    out.extend(id.to_le_bytes());
}

fn file(version: u32, meta: Vec<u8>, payload: Vec<u8>) -> Vec<u8> {
    let header = if version >= 22 { 48 } else { 20 };
    let offset = (header + meta.len()).next_multiple_of(16);
    let size = offset + payload.len();
    let mut out = vec![0; header];
    out[8..12].copy_from_slice(&version.to_be_bytes());
    if version >= 22 {
        out[20..24].copy_from_slice(&(meta.len() as u32).to_be_bytes());
        out[24..32].copy_from_slice(&(size as i64).to_be_bytes());
        out[32..40].copy_from_slice(&(offset as i64).to_be_bytes());
    } else {
        out[..4].copy_from_slice(&(meta.len() as u32).to_be_bytes());
        out[4..8].copy_from_slice(&(size as u32).to_be_bytes());
        out[12..16].copy_from_slice(&(offset as u32).to_be_bytes());
    }
    out.extend(meta);
    align(&mut out, 16);
    out.extend(payload);
    out
}

fn load(bytes: Vec<u8>) -> AssetsManager {
    let mut manager = AssetsManager::new();
    manager.load_from_memory("sample".into(), bytes).unwrap();
    manager
}

fn parse(bytes: Vec<u8>) -> SerializedFile {
    SerializedFile::parse(
        "test.assets".into(),
        None,
        ByteSource::from_vec(bytes),
        &Default::default(),
        &NullLogger,
    )
    .unwrap()
}

fn old_node(m: &mut Vec<u8>, ty: &str, name: &str, size: i32, index: i32, children: i32) {
    cstring(m, ty);
    cstring(m, name);
    ints(m, &[size, index, i32::from(ty == "Array"), 1, 0, children]);
}

#[test]
fn unity_4_7_2_v9_recursive_tree_and_signed_path_id() {
    let mut m = b"4.7.2\0".to_vec();
    ints(&mut m, &[5, 2, 49]);
    old_node(&mut m, "TextAsset", "Base", -1, 0, 0);
    ints(&mut m, &[-7]); // script type, distinct from the object's class ID
    old_node(&mut m, "MonoBehaviour", "Base", -1, 0, 2);
    old_node(&mut m, "string", "m_Name", -1, 1, 1);
    old_node(&mut m, "Array", "Array", -1, 2, 2);
    old_node(&mut m, "int", "size", 4, 3, 0);
    old_node(&mut m, "char", "data", 1, 4, 0);
    old_node(&mut m, "int", "score", 4, 5, 0);
    let mut data = vec![];
    string(&mut data, "Ada");
    ints(&mut data, &[12345]);
    ints(&mut m, &[0, 1, -42, 0, data.len() as i32, -7]); // bigID, count, object
    m.extend(114u16.to_le_bytes());
    m.extend(1u16.to_le_bytes()); // isDestroyed
    ints(&mut m, &[0]); // externals
    cstring(&mut m, "v9");
    let manager = load(file(9, m, data));
    let sf = &manager.assets_file_list[0];
    let obj = &sf.objects[0];
    assert_eq!((obj.path_id, obj.type_id, obj.class_id), (-42, -7, 114));
    assert_eq!((obj.serialized_type_index, obj.is_destroyed), (Some(1), 1));
    assert_eq!(sf.user_information, "v9");
    let key = manager.object_order[0];
    let value = manager.dump_object_json(key, None).unwrap();
    assert_eq!(value, serde_json::json!({"m_Name":"Ada", "score":12345}));
    assert!(
        manager
            .dump_object_text(key, None)
            .unwrap()
            .contains("\tint score = 12345\r\n")
    );
}

const HIGH_ID: i64 = 0x1_0000_0007;

fn asset_bundle_54() -> Vec<u8> {
    let mut data = vec![];
    string(&mut data, "bundle");
    ints(&mut data, &[1]);
    pptr(&mut data, HIGH_ID);
    ints(&mut data, &[1]);
    string(&mut data, "assets/test");
    for _ in 0..2 {
        // container value, main asset
        ints(&mut data, &[0, 1]);
        pptr(&mut data, HIGH_ID);
    }
    ints(&mut data, &[2, 28, 5, 49, 2]); // m_ClassVersionMap
    ints(&mut data, &[0x1234]);
    string(&mut data, "levels");
    ints(&mut data, &[2]);
    string(&mut data, "shared");
    string(&mut data, "audio");
    data.push(1);
    data
}

#[test]
fn unity_5_4_5f1_v15_class_version_map_and_stripped_objects() {
    let mut m = b"5.4.5f1\0".to_vec();
    ints(&mut m, &[13]);
    m.push(0); // no TypeTree
    ints(&mut m, &[2, -2]);
    m.extend([7; 16]); // script hash
    m.extend([8; 16]); // type hash
    ints(&mut m, &[142]);
    m.extend([9; 16]);

    let mut data = asset_bundle_54();
    let bundle_len = data.len();
    align(&mut data, 8);
    let mono_start = data.len();
    pptr(&mut data, 0);
    data.extend([1, 0, 0, 0]);
    pptr(&mut data, 77);
    string(&mut data, "demo");

    ints(&mut m, &[2]);
    align(&mut m, 4);
    m.extend(1i64.to_le_bytes());
    ints(&mut m, &[0, bundle_len as i32, 142]);
    m.extend(142u16.to_le_bytes());
    m.extend((-1i16).to_le_bytes());
    m.push(0);
    align(&mut m, 4);
    m.extend(HIGH_ID.to_le_bytes());
    ints(
        &mut m,
        &[mono_start as i32, (data.len() - mono_start) as i32, -2],
    );
    m.extend(114u16.to_le_bytes());
    m.extend(0i16.to_le_bytes());
    m.push(1);
    ints(&mut m, &[1, 0]); // script count and local file index
    align(&mut m, 4);
    m.extend(77i64.to_le_bytes());
    ints(&mut m, &[0]);
    m.push(0);

    let manager = load(file(15, m, data));
    let sf = &manager.assets_file_list[0];
    let obj = &sf.objects[1];
    assert_eq!((obj.class_id, obj.type_id, obj.stripped), (114, -2, 1));
    assert_eq!(obj.serialized_type_index, Some(0));
    assert_eq!(sf.types[0].script_id, Some([7; 16]));
    assert_eq!(sf.types[0].script_type_index, 0);
    assert_eq!(sf.script_types[0].local_identifier_in_file, 77);
    let ParsedObject::AssetBundle(ab) = &manager.objects[&manager.object_order[0]].parsed else {
        panic!("AssetBundle did not parse")
    };
    assert_eq!(ab.preload_table[0].path_id, HIGH_ID);
    assert_eq!(ab.container[0].1.asset, ab.main_asset.asset);
    assert_eq!(ab.runtime_compatibility, 0x1234);
    assert_eq!(ab.asset_bundle_name, "levels");
    assert_eq!(ab.dependencies, ["shared", "audio"]);
    assert!(ab.is_streamed_scene_asset_bundle);
}

#[test]
fn v16_type_id_is_an_index_and_script_index_is_still_per_object() {
    let mut m = b"5.5.0f3\0".to_vec();
    ints(&mut m, &[5]);
    m.push(0);
    ints(&mut m, &[2, 49]);
    m.extend([0; 17]); // isStrippedType + hash
    ints(&mut m, &[114]);
    m.push(1);
    m.extend([0xa1; 16]);
    m.extend([0xb2; 16]);
    ints(&mut m, &[1]);
    align(&mut m, 4);
    m.extend(HIGH_ID.to_le_bytes());
    ints(&mut m, &[0, 4, 1]); // no classID field
    m.extend(0i16.to_le_bytes());
    m.push(1);
    ints(&mut m, &[1, 0]);
    align(&mut m, 4);
    m.extend(29i64.to_le_bytes());
    ints(&mut m, &[0]);
    cstring(&mut m, "tail");
    let sf = parse(file(16, m, vec![0; 4]));
    let obj = &sf.objects[0];
    assert_eq!((obj.type_id, obj.class_id, obj.stripped), (1, 114, 1));
    assert_eq!(obj.serialized_type_index, Some(1));
    assert!(sf.types[1].is_stripped_type);
    assert_eq!(sf.types[1].script_type_index, 0);
    assert_eq!(sf.types[1].script_id, Some([0xa1; 16]));
    assert_eq!(sf.user_information, "tail");
}

fn unityfs(flags: u32, directory: &[u8], directory_size: usize, block: &[u8]) -> Vec<u8> {
    let mut b = b"UnityFS\0".to_vec();
    b.extend(7u32.to_be_bytes());
    cstring(&mut b, "5.x.x");
    cstring(&mut b, "2019.4.40f1");
    let pos = b.len();
    b.extend([0; 8]);
    b.extend((directory.len() as u32).to_be_bytes());
    b.extend((directory_size as u32).to_be_bytes());
    b.extend((flags | 0x40).to_be_bytes());
    align(&mut b, 16);
    if flags & 0x80 == 0 {
        b.extend(directory);
        b.extend(block);
    } else {
        b.extend(block);
        b.extend(directory);
    }
    let size = b.len() as i64;
    b[pos..pos + 8].copy_from_slice(&size.to_be_bytes());
    b
}

// Independent compressed vectors for a 436-byte v21 file and its 63-byte
// directory (one CAB-note entry). LZMA-alone minus bytes 5..13, or zstd -c.
// Both contain a TextAsset with a nine-node TypeTree using common strings.
fn compressed_bundle(tag: u32) -> Vec<u8> {
    let (block, directory) = match tag {
        1 => (
            "XQAAgAAAAGADkKvj0MvYGqYfYu4i87Wbm0dg2LNQNjdrCk7nPGzM+jcL0VFH3PqEcArloM0tFJzn76sC/+rAC39qQA5fXUWUmPLr74kOPviIBlrQ2zxt1BchxGEuU6aFMx4BQ8bB+eV+DuWUBdlLqfHKIxMw/X4LPk6i6HCy2EZZ5Vnlz4f+2a9mi2dYN7Suqt6qr9iPOOv52xCA",
            "XQAAgAAAAGbaZ5g/UUsf2g/mCZRC9jNAD5E2F2i3bAmGynX///vIgAA=",
        ),
        7 => (
            "KLUv/QRYNQUAIgkcJ5ApaQ1//Kv/5xHtXa+ctgQIUlMCH2qMhz2JIEmuFwDsWiONkE1kChMKIqIGSOHLQvQAPVEOxMOssTCUi+R2O9wI05ObAm6LiQCpbmWIGcVNBq2tdQvcdHDruNarm12pGJqHeZgB1Tg/YQO8wpawAxcAN2twFyglDzj21cnNYADmAw0DjYB2kHlgBgvMD4QFbAUswF4wMJhsKKxbyisw4OgAFOD5QUM=",
            "KLUv/QRYNQEA4AAAAQAAAbQAAACzAAcAAAABAARDQUItbm90ZQADAD0FABxrBlisdXfo",
        ),
        _ => unreachable!(),
    };
    let decode = |s| base64::engine::general_purpose::STANDARD.decode(s).unwrap();
    unityfs(tag, &decode(directory), 63, &decode(block))
}

fn assert_v21(manager: &AssetsManager) {
    let sf = &manager.assets_file_list[0];
    assert_eq!(sf.header.raw_version, 21);
    assert_eq!(sf.version.full_version, "2019.4.40f1");
    assert_eq!(sf.user_information, "v21");
    assert_eq!(sf.types[0].type_dependencies, [3]);
    let key = manager.object_order[0];
    assert_eq!(key.path_id, HIGH_ID);
    let ParsedObject::TextAsset(asset) = &manager.objects[&key].parsed else {
        panic!("TextAsset did not parse")
    };
    assert_eq!(asset.name, "note");
    assert_eq!(asset.script, b"UnityFS");
    let json = manager.dump_object_json(key, None).unwrap();
    assert_eq!(json["m_Script"], "UnityFS");
}

#[test]
fn unity_2019_4_40f1_v21_lzma_directory_and_block() {
    assert_v21(&load(compressed_bundle(1)));
}

#[test]
fn unity_2019_4_40f1_v21_custom_zstd_directory_and_block() {
    let mut manager = AssetsManager::new();
    let options = &mut manager.options.game_specific.bundles;
    options.custom_block_info_compression = CompressionType::Zstd;
    options.custom_block_compression = CompressionType::Zstd;
    manager
        .load_from_memory("custom".into(), compressed_bundle(7))
        .unwrap();
    assert_v21(&manager);
}

fn plain_bundle(name: &str, data: &[u8], at_end: bool) -> Vec<u8> {
    let mut dir = vec![0; 16];
    dir.extend(1i32.to_be_bytes());
    dir.extend((data.len() as u32).to_be_bytes());
    dir.extend((data.len() as u32).to_be_bytes());
    dir.extend(0u16.to_be_bytes());
    dir.extend(1i32.to_be_bytes());
    dir.extend(0i64.to_be_bytes());
    dir.extend((data.len() as i64).to_be_bytes());
    dir.extend(0u32.to_be_bytes());
    cstring(&mut dir, name);
    unityfs(if at_end { 0x80 } else { 0 }, &dir, dir.len(), data)
}

#[test]
fn adjacent_unityfs_bundles_load_and_extract_in_order() {
    let first = plain_bundle("first.resS", b"abc", true);
    let second = plain_bundle("second.resS", b"xyz", false);
    assert!(first.len() < 200 && second.len() < 200);
    let joined = [first, second].concat();
    let manager = load(joined.clone());
    for (name, data) in [("first.resS", b"abc"), ("second.resS", b"xyz")] {
        assert_eq!(
            manager
                .resource_registry
                .get(name)
                .unwrap()
                .read_all()
                .unwrap(),
            data
        );
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("two.bundle");
    std::fs::write(&path, joined).unwrap();
    assert_eq!(manager.extract_archive_file(&path, tmp.path()).unwrap(), 2);
    assert_eq!(
        std::fs::read(tmp.path().join("first.resS")).unwrap(),
        b"abc"
    );
    assert_eq!(
        std::fs::read(tmp.path().join("bundle_1/second.resS")).unwrap(),
        b"xyz"
    );

    let combined = [compressed_bundle(1), plain_bundle("tail", b"end", false)].concat();
    let manager = load(combined);
    assert_v21(&manager);
    assert_eq!(
        manager
            .resource_registry
            .get("tail")
            .unwrap()
            .read_all()
            .unwrap(),
        b"end"
    );
}

fn web_file(signature: &str, entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = vec![];
    cstring(&mut out, signature);
    let mut offset = out.len() + 4 + entries.iter().map(|(n, _)| 12 + n.len()).sum::<usize>();
    ints(&mut out, &[offset as i32]);
    for (name, bytes) in entries {
        ints(
            &mut out,
            &[offset as i32, bytes.len() as i32, name.len() as i32],
        );
        out.extend(name.as_bytes());
        offset += bytes.len();
    }
    for (_, bytes) in entries {
        out.extend(*bytes);
    }
    out
}

#[test]
fn unity_and_tuanjie_webfiles_dispatch_nested_files() {
    for signature in ["UnityWebData1.0", "TuanjieWebData1.0"] {
        let bytes = web_file(
            signature,
            &[
                ("data/test.bundle", &compressed_bundle(1)),
                ("data/图.resS", b"ok"),
            ],
        );
        let reader =
            FileReader::new("web.data".into(), ByteSource::from_vec(bytes.clone())).unwrap();
        assert_eq!(reader.file_type, FileType::WebFile);
        let manager = load(bytes);
        assert_v21(&manager);
        assert_eq!(
            manager
                .resource_registry
                .get("图.resS")
                .unwrap()
                .read_all()
                .unwrap(),
            b"ok"
        );
    }
}

#[test]
fn webfile_rejects_path_crossing_the_header_boundary() {
    let mut bytes = web_file("UnityWebData1.0", &[("name", b"data")]);
    let size = (bytes.len() - 5) as i32;
    bytes[16..20].copy_from_slice(&size.to_le_bytes());
    assert!(
        AssetsManager::new()
            .load_from_memory("bad".into(), bytes)
            .is_err()
    );
}

// A "tthm" tree with a root and one child. Each tree has its own local
// string buffer. v26 uses an independent tree version and a hash table.
fn tree_blob(format: u32, field: &str, shared: Option<u8>) -> Vec<u8> {
    let mut b = vec![];
    let version = if format == 23 { 23 } else { 1 };
    ints(&mut b, &[0x7474686d, version, 2, field.len() as i32 + 1]);
    let common = i32::MIN;
    b.extend([1, 0, 0, 0]);
    ints(&mut b, &[common + 536, common + 55, 4, 0, 0, 0, 0]);
    b.extend([1, 0, 1, if shared.is_some() { 0x20 } else { 0 }]);
    let child_type = if shared.is_some() { 536 } else { 222 };
    ints(&mut b, &[common + child_type, 0, 4, 1, 0, 0, 0]);
    cstring(&mut b, field);
    if format >= 26 {
        ints(&mut b, &[i32::from(shared.is_some())]);
        if let Some(hash) = shared {
            b.extend([hash; 16]);
        }
    }
    b
}

fn type_record(m: &mut Vec<u8>, class: i32, hash: u8, tree: &[u8]) {
    ints(m, &[class]);
    m.extend([0, 0xff, 0xff]); // isStrippedType, scriptTypeIndex
    m.extend([1; 16]); // old type hash
    hash_record(m, hash, tree);
}

fn hash_record(m: &mut Vec<u8>, hash: u8, tree: &[u8]) {
    m.extend([hash; 16]);
    ints(m, &[tree.len() as i32]);
    m.extend(tree);
}

fn modern_object(m: &mut Vec<u8>) {
    ints(m, &[1]);
    align(m, 4);
    m.extend(HIGH_ID.to_le_bytes());
    m.extend(0i64.to_le_bytes());
    ints(m, &[4, 0, 0, 0]); // size, type, scripts, externals
}

fn extracted_file() -> Vec<u8> {
    let mut m = b"6000.5.0f1\0".to_vec();
    ints(&mut m, &[5]);
    m.push(1);
    ints(&mut m, &[2]);
    type_record(&mut m, 0, 0xab, &[]);
    ints(&mut m, &[1, 0]);
    type_record(&mut m, 1, 0xcc, &tree_blob(23, "inline", None));
    ints(&mut m, &[0]);
    modern_object(&mut m);
    ints(&mut m, &[1]); // refTypes
    type_record(&mut m, -1, 0xab, &[]);
    for name in ["Record", "Tests", "Assembly", "v23"] {
        cstring(&mut m, name);
    }
    file(23, m, 123i32.to_le_bytes().to_vec())
}

#[test]
fn unity_6000_5_0f1_v23_tthm_inline_and_external_reference_types() {
    let mut sf = parse(extracted_file());
    assert!(sf.has_extracted_typetrees);
    assert_eq!(sf.header.raw_version, 23);
    assert_eq!(sf.version.full_version, "6000.5.0f1");
    assert_eq!(
        sf.types[1].type_tree.as_ref().unwrap().nodes[1].name,
        "inline"
    );
    assert_eq!(sf.ref_types[0].klass_name.as_deref(), Some("Record"));
    assert_eq!(sf.user_information, "v23");
    let registry = ResourceRegistry::new();
    sf.resolve_extracted_typetrees(&registry, &NullLogger);
    assert!(sf.has_extracted_typetrees);
    let hash = "ab".repeat(16);
    let blob = tree_blob(23, "answer", None);
    registry.insert(&hash, ByteSource::from_vec(blob.clone()));
    sf.resolve_extracted_typetrees(&registry, &NullLogger);
    assert!(!sf.has_extracted_typetrees);
    for st in [&sf.types[0], &sf.ref_types[0]] {
        let tree = st.type_tree.as_ref().unwrap();
        assert_eq!(tree.string_buffer, b"answer\0");
        assert_eq!(tree.nodes[1].name, "answer");
    }
    let manager = load(web_file(
        "UnityWebData1.0",
        &[("test.assets", &extracted_file()), (&hash, &blob)],
    ));
    assert_eq!(
        manager
            .dump_object_json(manager.object_order[0], None)
            .unwrap()["answer"],
        123
    );
}

fn shared_file(outer: &[u8], inner: &[u8], leaf: &[u8]) -> Vec<u8> {
    let mut m = b"6000.7.0b2\0".to_vec();
    ints(&mut m, &[5]);
    m.push(1);
    ints(&mut m, &[1]);
    type_record(&mut m, 0, 0xaa, outer);
    ints(&mut m, &[0]); // type dependencies
    modern_object(&mut m);
    ints(&mut m, &[0, 2]); // ref types, shared subtree count
    hash_record(&mut m, 0xbb, inner);
    hash_record(&mut m, 0xcc, leaf);
    cstring(&mut m, "v26");
    file(26, m, (-98i32).to_le_bytes().to_vec())
}

#[test]
fn unity_6000_7_0b2_v26_nested_shared_subtrees() {
    let outer = tree_blob(26, "outer", Some(0xbb));
    let inner = tree_blob(26, "inner", Some(0xcc));
    let leaf = tree_blob(26, "number", None);
    let manager = load(shared_file(&outer, &inner, &leaf));
    let sf = &manager.assets_file_list[0];
    assert_eq!(sf.version.full_version, "6000.7.0b2");
    assert_eq!(sf.user_information, "v26");
    assert_eq!(sf.shared_subtrees.len(), 2);
    let tree = sf.types[0].type_tree.as_ref().unwrap();
    assert_eq!(tree.nodes.len(), 4);
    for (i, node) in tree.nodes.iter().enumerate() {
        assert_eq!((node.index, node.level), (i as i32, i as i32));
        assert!(!node.is_shared_subtree());
    }
    let value = manager
        .dump_object_json(manager.object_order[0], None)
        .unwrap();
    assert_eq!(value["outer"]["inner"]["number"], -98);
}

#[test]
fn v26_late_shared_resources_expand_once_and_cycles_are_rejected() {
    let mut manager = load(shared_file(&[], &tree_blob(26, "inner", Some(0xcc)), &[]));
    manager
        .load_from_memory("aa".repeat(16), tree_blob(26, "outer", Some(0xbb)))
        .unwrap();
    manager
        .load_from_memory("cc".repeat(16), tree_blob(26, "number", None))
        .unwrap();
    assert_eq!(manager.object_order.len(), 1);
    let value = manager
        .dump_object_json(manager.object_order[0], None)
        .unwrap();
    assert_eq!(value["outer"]["inner"]["number"], -98);

    let cycle = shared_file(
        &tree_blob(26, "outer", Some(0xbb)),
        &tree_blob(26, "recursive", Some(0xbb)),
        &[],
    );
    let sf = parse(cycle);
    assert!(sf.types[0].type_tree.is_none());
}

fn texture(format: TextureFormat, width: i32, height: i32, raw: &[u8]) -> Texture2D {
    Texture2D {
        name: "fixture".into(),
        width,
        height,
        complete_image_size: raw.len() as u32,
        texture_format: format,
        mip_count: 1,
        is_readable: true,
        image_count: 1,
        texture_dimension: 2,
        texture_settings: Default::default(),
        lightmap_format: 0,
        color_space: 1,
        platform_blob: vec![],
        stream_data: Default::default(),
        image_data: ResourceData::inline(
            ByteSource::from_vec(raw.to_vec()),
            0,
            raw.len() as u64,
            EndianType::LittleEndian,
        ),
        platform: BuildTarget::StandaloneWindows,
        version: UnityVersion::new(2019, 4, 40),
    }
}

#[test]
fn texture_channel_order_and_bit_expansion() {
    use TextureFormat::*;
    let cases: &[(TextureFormat, &[u8], [u8; 4])] = &[
        (Alpha8, &[91], [255, 255, 255, 91]),
        (RGB565, &[0x1f, 0xfc], [255, 130, 255, 255]),
        (ARGB4444, &[0x23, 0xa1], [17, 34, 51, 170]),
        (RGBA4444, &[0x3a, 0x12], [17, 34, 51, 170]),
        (R16, &[0, 128], [128, 0, 0, 255]),
        (R16, &[255, 255], [255, 0, 0, 255]),
        (RG16, &[15, 247], [15, 247, 0, 255]),
        (R8, &[17], [17, 0, 0, 255]),
    ];
    for &(fmt, bytes, expected) in cases {
        let t = texture(fmt, 1, 1, bytes);
        assert_eq!(
            decode_texture2d(&t, false).unwrap().get_pixel(0, 0).0,
            expected,
            "{fmt:?}"
        );
        let short = texture(fmt, 2, 1, bytes);
        assert!(decode_texture2d(&short, false).is_err(), "{fmt:?}");
    }
    let mut t = texture(RGB565, 1, 1, &[0xf8, 0]);
    t.image_data.endian = EndianType::BigEndian;
    assert_eq!(
        decode_texture2d(&t, false).unwrap().as_raw(),
        &[255, 0, 0, 255]
    );
}

#[test]
fn dxt1_and_dxt5_interpolate_correctly_at_cropped_edges() {
    let dxt1 = texture(
        TextureFormat::DXT1,
        3,
        2,
        &[0, 0xf8, 31, 0, 0xe4, 0x55, 0, 0],
    );
    let image = decode_texture2d(&dxt1, false).unwrap();
    assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(1, 0).0, [0, 0, 255, 255]);
    assert_eq!(image.get_pixel(2, 0).0, [170, 0, 85, 255]);
    assert_eq!(
        decode_texture2d(&dxt1, true).unwrap().get_pixel(0, 0).0,
        [0, 0, 255, 255]
    );

    // BC3 uses four colors even for ascending and identical endpoints.
    let block = [
        210, 0, 0x88, 0x06, 0, 0, 0, 0, 31, 0, 0, 0xf8, 0xe4, 0, 0, 0,
    ];
    let image = decode_texture2d(&texture(TextureFormat::DXT5, 4, 4, &block), false).unwrap();
    assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 210]);
    assert_eq!(image.get_pixel(1, 0).0, [255, 0, 0, 0]);
    assert_eq!(image.get_pixel(2, 0).0, [85, 0, 170, 180]);
    assert_eq!(image.get_pixel(3, 0).0, [170, 0, 85, 150]);
}

#[test]
fn dxt5nm_uses_alpha_and_green_and_reconstructs_blue() {
    let mut block = [
        128, 0, 0, 0, 0, 0, 0, 0, 0, 0xfc, 0, 0xfc, 255, 255, 255, 255,
    ];
    let mut t = texture(TextureFormat::DXT5, 4, 4, &block);
    assert_eq!(
        decode_texture2d(&t, false).unwrap().get_pixel(0, 0).0,
        [255, 130, 0, 128]
    );
    t.lightmap_format = 3;
    let image = decode_texture2d(&t, false).unwrap();
    assert!(image.pixels().all(|p| p.0 == [128, 130, 254, 255]));
    block[0] = 255;
    let mut t = texture(TextureFormat::DXT5, 4, 4, &block);
    t.lightmap_format = 3;
    assert_eq!(
        decode_texture2d(&t, false).unwrap().get_pixel(0, 0).0,
        [255, 130, 127, 255]
    );
}

#[test]
fn switch_deswizzles_two_gobs_per_block_and_crops_padding() {
    // 17 RGBA pixels span two GOB columns. The first two GOBs are
    // stacked vertically, followed by the second column.
    let mut raw = vec![0; 2048];
    for (offset, value) in [
        (0, 1),
        (16, 2),
        (32, 3),
        (256, 4),
        (512, 5),
        (1024, 6),
        (1536, 7),
    ] {
        raw[offset..offset + 4].copy_from_slice(&[value, 12, 34, 255]);
    }
    let mut t = texture(TextureFormat::RGB24, 17, 9, &raw);
    t.platform = BuildTarget::Switch;
    t.platform_blob = vec![0; 12];
    t.platform_blob[8] = 1;
    let image = decode_texture2d(&t, false).unwrap();
    for (x, y, value) in [
        (0, 0, 1),
        (0, 1, 2),
        (4, 0, 3),
        (8, 0, 4),
        (0, 8, 5),
        (16, 0, 6),
        (16, 8, 7),
    ] {
        assert_eq!(image.get_pixel(x, y).0, [value, 12, 34, 255]);
    }
    t.platform_blob[8] = 16;
    assert!(decode_texture2d(&t, false).is_err());
}

#[test]
fn image_encoder_round_trips() {
    let t = texture(TextureFormat::RGBA32, 8, 8, &[27, 88, 205, 111].repeat(64));
    let image = decode_texture2d(&t, false).unwrap();
    for (format, codec) in [
        (ImageFormat::Webp, image::ImageFormat::WebP),
        (ImageFormat::Png, image::ImageFormat::Png),
        (ImageFormat::Tga, image::ImageFormat::Tga),
        (ImageFormat::Bmp, image::ImageFormat::Bmp),
        (ImageFormat::Jpeg, image::ImageFormat::Jpeg),
    ] {
        let encoded = encode_image(&image, format).unwrap();
        let roundtrip = image::load_from_memory_with_format(&encoded, codec)
            .unwrap()
            .to_rgba8();
        assert_eq!(roundtrip.dimensions(), (8, 8));
        if format == ImageFormat::Jpeg {
            for pixel in roundtrip.pixels() {
                for (actual, expected) in pixel.0.into_iter().zip([27, 88, 205, 255]) {
                    assert!(actual.abs_diff(expected) <= 3);
                }
            }
        } else {
            assert_eq!(roundtrip, image, "{format:?}");
        }
    }
}

fn node(level: i32, ty: &str, name: &str, bytes: i32) -> TypeTreeNode {
    TypeTreeNode {
        level,
        type_name: ty.into(),
        name: name.into(),
        byte_size: bytes,
        ..Default::default()
    }
}

#[test]
fn typetree_char_width_empty_string_alignment_and_typeless_data() {
    let tree = TypeTree {
        nodes: vec![
            node(0, "Example", "Base", -1),
            node(1, "char", "tag", 1),
            node(1, "string", "empty", -1),
            node(2, "Array", "Array", -1),
            node(3, "int", "size", 4),
            node(3, "char", "data", 1),
            node(1, "char", "wide", 2),
            node(1, "TypelessData", "blob", -1),
            node(1, "int", "trailer", 4),
        ],
        ..Default::default()
    };
    let mut bytes = vec![b'b'];
    string(&mut bytes, "");
    bytes.extend(0x3a9u16.to_le_bytes());
    ints(&mut bytes, &[2]);
    bytes.extend([1, 2]);
    ints(&mut bytes, &[333]);
    let mut reader = EndianReader::from_bytes(bytes, EndianType::LittleEndian);
    let version = UnityVersion::new(2021, 3, 0);
    let value = read_type_value(&tree, &mut reader, &version).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "tag": "b", "empty":"", "wide":"Ω", "blob":{"Offset":14,"Size":2}, "trailer":333
        })
    );
    reader.set_position(0);
    let dump = read_type_string(&tree, &mut reader, &version).unwrap();
    assert!(dump.contains("int trailer = 333"));
    assert_eq!(reader.remaining(), 0);
}

#[test]
fn malformed_map_and_array_trees_do_not_panic_or_return_partial_json() {
    for ty in ["map", "vector"] {
        let tree = TypeTree {
            nodes: vec![
                node(0, "Root", "Base", -1),
                node(1, ty, "field", -1),
                node(2, "Array", "Array", -1),
            ],
            ..Default::default()
        };
        let mut reader = EndianReader::from_bytes(vec![1, 0, 0, 0, 5], EndianType::LittleEndian);
        let version = UnityVersion::new(2017, 4, 0);
        assert!(read_type_value(&tree, &mut reader, &version).is_err());
        reader.set_position(0);
        let _partial = read_type_string(&tree, &mut reader, &version).unwrap();
    }
}

#[test]
fn packed_components_count_scalars_and_use_the_correct_quaternion_bits() {
    let packed = PackedFloatVector {
        num_items: 6,
        range: 15.0,
        start: 0.0,
        data: vec![0x21, 0x43, 0x65],
        bit_size: 4,
    };
    assert_eq!(packed.unpack_floats(3, 12), [1., 2., 3., 4., 5., 6.]);
    assert_eq!(packed.unpack_floats_range(3, 12, 3, 1), [4., 5., 6.]);
    assert!(packed.unpack_floats_range(3, 12, 4, 1).is_empty());
    // Omit negative W. The next component (X) uses 9 bits, Y and Z use 10.
    let bits = 7u32 | (256 << 3) | (512 << 12) | (512 << 22);
    let packed = PackedQuatVector {
        num_items: 1,
        data: bits.to_le_bytes().to_vec(),
    };
    let q = packed.unpack_quats()[0];
    assert!(q.x.abs() < 0.002 && q.y.abs() < 0.001 && q.z.abs() < 0.001);
    assert!(q.w < -0.999);
}

#[test]
fn unity_2_and_3_legacy_metadata_after_the_object_data() {
    for version in [6u32, 8] {
        let mut data = vec![];
        string(&mut data, "mips");
        ints(&mut data, &[4, 2, 11, 1]); // Alpha8, levels 4x2, 2x1 and 1x1
        data.push(1); // m_MipMap
        if version == 8 {
            data.extend([1, 0]); // m_IsReadable and m_ReadAllowed
        }
        align(&mut data, 4);
        ints(&mut data, &[1, 2, 1, 2, 0, 0]); // image count, dimension, GLTextureSettings
        if version == 8 {
            ints(&mut data, &[0, 1]); // lightmap format and color space
        }
        ints(&mut data, &[11]);
        data.extend(1..=11);
        let mut m = vec![0]; // endian byte lives at start of metadata
        if version == 8 {
            cstring(&mut m, "3.5.7f6");
            ints(&mut m, &[5]);
        }
        ints(&mut m, &[1, 28]);
        old_node(&mut m, "Texture2D", "Base", -1, 0, 0);
        if version == 8 {
            ints(&mut m, &[0]); // bigIDEnabled
        }
        ints(&mut m, &[1, 11, 0, data.len() as i32, 28, 28, 0]);
        cstring(&mut m, "legacy");
        let mut b = vec![];
        for word in [
            m.len() as u32,
            (16 + data.len() + m.len()) as u32,
            version,
            16,
        ] {
            b.extend(word.to_be_bytes());
        }
        b.extend(data);
        b.extend(m);
        let manager = load(b);
        let sf = &manager.assets_file_list[0];
        assert_eq!(sf.user_information, "legacy");
        assert_eq!(sf.version.major, if version == 6 { 2 } else { 3 });
        let ParsedObject::Texture2D(t) = &manager.objects[&manager.object_order[0]].parsed else {
            panic!("v{version} Texture2D did not parse")
        };
        assert_eq!((t.width, t.height, t.mip_count), (4, 2, 3));
        assert_eq!(
            decode_texture2d(t, false).unwrap().get_pixel(3, 1).0,
            [255, 255, 255, 8]
        );
    }
}

fn binary_object(
    format: u32,
    version: &str,
    platform: i32,
    class: i32,
    object: Vec<u8>,
) -> Vec<u8> {
    let mut m = vec![];
    cstring(&mut m, version);
    ints(&mut m, &[platform]);
    m.push(0); // m_EnableTypeTree
    ints(&mut m, &[1, class]);
    m.extend([0, 255, 255]);
    m.extend([0; 16]);
    ints(&mut m, &[1]);
    align(&mut m, 4);
    m.extend(HIGH_ID.to_le_bytes());
    if format >= 22 {
        m.extend(0i64.to_le_bytes());
    } else {
        ints(&mut m, &[0]);
    }
    ints(&mut m, &[object.len() as i32, 0, 0, 0]);
    if format >= 20 {
        ints(&mut m, &[0]);
    }
    if format >= 26 {
        ints(&mut m, &[0]);
    }
    m.push(0);
    file(format, m, object)
}

#[test]
fn unity_2017_to_2023_binary_texture_layouts() {
    for (format, version, year) in [
        (17, "2017.4.40f1", 2017),
        (17, "2018.2.21f1", 2018),
        (21, "2019.4.40f1", 2019),
        (22, "2020.3.48f1", 2020),
        (22, "2021.3.20f1", 2021),
        (22, "2022.3.20f1", 2022),
        (22, "2023.2.8f1", 2023),
    ] {
        let mut data = vec![];
        string(&mut data, "rgba");
        if year < 2023 {
            ints(&mut data, &[4]); // forced fallback
            data.push(0);
        }
        if year >= 2020 {
            data.push(1); // alpha channel optional
        }
        align(&mut data, 4);
        ints(&mut data, &[1, 1, 4]);
        if year >= 2020 {
            ints(&mut data, &[0]); // stripped mips
        }
        ints(&mut data, &[4, 1]); // RGBA32, mip count
        data.push(1);
        if year >= 2020 {
            data.push(0);
        }
        if year >= 2019 {
            data.push(0);
        }
        if year >= 2022 {
            align(&mut data, 4);
            string(&mut data, "group");
        }
        if year >= 2018 {
            data.push(1);
        }
        align(&mut data, 4);
        if year >= 2018 {
            ints(&mut data, &[25]);
        }
        ints(&mut data, &[1, 2, 1, 7, 0, 0, 1, 2, 0, 1]);
        if year >= 2020 {
            ints(&mut data, &[3]);
            data.extend([11, 22, 33, 0]);
        }
        ints(&mut data, &[4]);
        data.extend([11, 22, 33, 44]);
        let manager = load(binary_object(format, version, 5, 28, data));
        let ParsedObject::Texture2D(t) = &manager.objects[&manager.object_order[0]].parsed else {
            panic!("{version} Texture2D did not parse")
        };
        assert_eq!(
            (t.texture_settings.aniso, t.texture_settings.wrap_w),
            (7, 2)
        );
        assert_eq!(
            decode_texture2d(t, false).unwrap().get_pixel(0, 0).0,
            [11, 22, 33, 44],
            "{version}"
        );
    }
}

#[test]
fn tuanjie_1_9_texture_format_remapping_and_multiformat_settings() {
    let source = image::RgbaImage::from_pixel(2, 2, image::Rgba([50, 125, 200, 175]));
    for (tag, format, expected) in [
        (75, ImageFormat::Png, TextureFormat::PNG_32_RGBA),
        (78, ImageFormat::Webp, TextureFormat::WebP_32),
    ] {
        let encoded = encode_image(&source, format).unwrap();
        let mut data = vec![];
        string(&mut data, "tuanjie");
        ints(&mut data, &[4, 0, 2, 2, encoded.len() as i32, 0]);
        ints(&mut data, &[0, 7, 1, 0]); // WebStreaming, PriorityLevel, UploadedMode, DataStreamData
        string(&mut data, "");
        ints(&mut data, &[tag, 3]);
        data.extend([1, 2, 3, 0]);
        ints(&mut data, &[1, 1]); // one mip, readable
        string(&mut data, "group");
        ints(
            &mut data,
            &[0, 0, 1, 2, 1, 1, 0, 0, 1, 2, 0, 1, 0, encoded.len() as i32],
        );
        data.extend(encoded);
        let manager = load(binary_object(22, "2022.3.62t8", 47, 28, data));
        assert_eq!(manager.assets_file_list[0].target_platform_name, "MiniGame");
        let ParsedObject::Texture2D(t) = &manager.objects[&manager.object_order[0]].parsed else {
            panic!("Tuanjie Texture2D did not parse")
        };
        assert_eq!(t.texture_format, expected);
        assert_eq!(decode_texture2d(t, false).unwrap(), source);
    }
}

#[test]
fn unity_7000_0_animation_discrete_curves_and_binding_metadata() {
    let mut d = vec![];
    string(&mut d, "walk");
    d.extend([0, 0, 1, 0]); // legacy, compressed, high quality, padding
    ints(&mut d, &[0; 7]); // rotation through PPtr curves
    ints(&mut d, &[1, 1, 0, 7]); // one discrete curve with one key (t=0, value=7)
    string(&mut d, "mode");
    string(&mut d, "root");
    ints(&mut d, &[1]);
    pptr(&mut d, 0);
    ints(&mut d, &[1]);
    d.extend(48f32.to_le_bytes());
    ints(&mut d, &[2]);
    d.extend([0; 24]); // bounds

    let mut muscle = vec![0; 200]; // human pose with empty goals and DoF arrays
    muscle.extend([0; 172]); // four transforms and average speed
    ints(&mut muscle, &[0, 0x0001_0002]); // streamed clip, two curves + one discrete
    ints(&mut muscle, &[0; 6]); // empty dense and constant clips
    muscle.extend(0.5f32.to_le_bytes());
    muscle.extend(1.5f32.to_le_bytes());
    ints(&mut muscle, &[0; 7]); // four floats, indices, deltas, reference pose
    muscle.extend([0; 12]); // eleven booleans and alignment
    ints(&mut d, &[muscle.len() as i32]);
    d.extend(muscle);

    ints(&mut d, &[1, 123, 456]); // count, path, attribute
    pptr(&mut d, 0);
    ints(&mut d, &[1]);
    d.extend([0, 0, 1, 0, 0xef, 0xbe, 0, 0]); // flags, metadata, alignment
    ints(&mut d, &[1]);
    pptr(&mut d, HIGH_ID);
    ints(&mut d, &[0, 0]); // root/motion flags and event count
    let manager = load(binary_object(26, "7000.0.0a10", 5, 74, d));
    let ParsedObject::AnimationClip(clip) = &manager.objects[&manager.object_order[0]].parsed
    else {
        panic!("AnimationClip did not parse")
    };
    assert_eq!((clip.sample_rate, clip.wrap_mode), (48., 2));
    assert_eq!(clip.muscle_clip.stop_time, 1.5);
    assert_eq!(clip.muscle_clip.clip.streamed_clip.curve_count, 2);
    assert_eq!(
        clip.clip_binding_constant.generic_bindings[0].attribute,
        456
    );
    assert_eq!(
        clip.clip_binding_constant.pptr_curve_mapping[0].path_id,
        HIGH_ID
    );
}

#[test]
fn v6_unityfs_optional_alignment_is_not_confused_with_leading_zeroes() {
    let zeros = [0; 32];
    for at_end in [false, true] {
        for padded in [false, true] {
            let mut b = plain_bundle("zeros", &zeros, at_end);
            b[8..12].copy_from_slice(&6u32.to_be_bytes());
            if !padded {
                // Signature, version, two C strings, then the 20-byte size/flags fields.
                let size_pos = 8 + 4 + 6 + 12;
                b.drain(size_pos + 20..64);
                let len = b.len() as i64;
                b[size_pos..size_pos + 8].copy_from_slice(&len.to_be_bytes());
            }
            let manager = load(b);
            let resource = manager.resource_registry.get("zeros").unwrap_or_else(|| {
                panic!("missing v6 entry with padded={padded} and directory at end={at_end}")
            });
            assert_eq!(resource.read_all().unwrap(), zeros);
        }
    }
}

#[test]
fn serialized_object_ranges_and_reads_stop_at_the_declared_end() {
    let mut bytes = binary_object(22, "2021.3.0f1", 5, 49, vec![0; 8]);
    let data_offset = i64::from_be_bytes(bytes[32..40].try_into().unwrap()) as usize;
    // Extra bytes beyond this object's length cannot complete an invalid field.
    bytes[data_offset..data_offset + 4].copy_from_slice(&8i32.to_le_bytes());
    bytes.extend([4; 8]);
    let len = bytes.len() as i64;
    bytes[24..32].copy_from_slice(&len.to_be_bytes());
    let manager = load(bytes.clone());
    assert!(matches!(
        manager.objects[&manager.object_order[0]].parsed,
        ParsedObject::RawObject
    ));
    let mut reader = manager.make_object_reader(manager.object_order[0]).unwrap();
    assert!(reader.read_vec3().is_err());

    // The actual payload is only 16 bytes long. A large relative offset
    // would overflow if it were added to the data offset before validation.
    let marker = HIGH_ID.to_le_bytes();
    let start = bytes
        .windows(marker.len())
        .position(|w| w == marker)
        .unwrap()
        + 8;
    bytes[start..start + 8].copy_from_slice(&i64::MAX.to_le_bytes());
    assert!(
        AssetsManager::new()
            .load_from_memory("bad".into(), bytes)
            .is_err()
    );
}

#[test]
fn big_endian_v9_big_id_and_little_endian_v21_in_one_stream() {
    let mut data = vec![];
    for value in [b"name", b"body"] {
        data.extend(4i32.to_be_bytes());
        data.extend(value);
    }
    let mut m = b"4.7.2\0".to_vec();
    for n in [11i32, 1, 49] {
        m.extend(n.to_be_bytes());
    }
    m.extend(b"TextAsset\0Base\0");
    for n in [-1i32, 0, 0, 1, 0, 0, 1, 1] {
        // root, bigIDEnabled, object count
        m.extend(n.to_be_bytes());
    }
    m.extend(HIGH_ID.to_be_bytes());
    for n in [0, data.len() as i32, 49] {
        m.extend(n.to_be_bytes());
    }
    m.extend(49u16.to_be_bytes());
    m.extend([0; 7]); // isDestroyed, externals, user information
    let mut asset = file(9, m, data);
    asset[16] = 1;
    let first = plain_bundle("CAB-be", &asset, false);
    let manager = load([first, compressed_bundle(1)].concat());
    assert_eq!(manager.assets_file_list.len(), 2);
    assert_eq!(
        manager.assets_file_list[0].file_endian,
        EndianType::BigEndian
    );
    assert_eq!(
        manager.assets_file_list[1].file_endian,
        EndianType::LittleEndian
    );
    assert_eq!(manager.object_order.len(), 2);
    for (index, expected) in [b"body".as_slice(), b"UnityFS"].into_iter().enumerate() {
        let key = manager.object_order[index];
        assert_eq!((key.file_index, key.path_id), (index, HIGH_ID));
        let ParsedObject::TextAsset(text) = &manager.objects[&key].parsed else {
            panic!("TextAsset did not parse")
        };
        assert_eq!(text.script, expected);
    }
}
