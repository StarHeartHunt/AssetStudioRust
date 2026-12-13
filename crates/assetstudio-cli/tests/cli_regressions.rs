use assetstudio_core::archive::bundle_file::archive_flags;
use assetstudio_core::class_id::ClassIDType;
use assetstudio_core::classes::TextureFormat;
use assetstudio_core::BuildTarget;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TestDir(PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "assetstudio_cli_test_{}_{}_{}",
            std::process::id(),
            tag,
            id
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn build_serialized_file(obj_blobs: &[(i64, i32, Vec<u8>)]) -> Vec<u8> {
    let mut class_ids = Vec::new();
    for (_, cid, _) in obj_blobs {
        if !class_ids.contains(cid) {
            class_ids.push(*cid);
        }
    }
    let mut meta = Vec::new();
    meta.extend_from_slice(b"2022.3.20f1\0");
    meta.extend_from_slice(&(BuildTarget::StandaloneWindows64 as i32).to_le_bytes());
    meta.push(0);
    meta.extend_from_slice(&(class_ids.len() as i32).to_le_bytes());
    for &cid in &class_ids {
        meta.extend_from_slice(&cid.to_le_bytes());
        meta.push(0);
        meta.extend_from_slice(&(-1i16).to_le_bytes());
        meta.extend_from_slice(&[0u8; 16]);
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
    meta.extend_from_slice(&0i32.to_le_bytes());
    meta.extend_from_slice(&0i32.to_le_bytes());
    meta.extend_from_slice(&0i32.to_le_bytes());
    meta.push(0);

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
    file.push(0);
    file.extend_from_slice(&[0u8; 3]);
    file.extend_from_slice(&(meta.len() as u32).to_be_bytes());
    file.extend_from_slice(&(total_size as i64).to_be_bytes());
    file.extend_from_slice(&(data_offset as i64).to_be_bytes());
    file.extend_from_slice(&0i64.to_be_bytes());
    file.extend_from_slice(&meta);
    while file.len() < data_offset {
        file.push(0);
    }
    file.extend_from_slice(&obj_data);
    file
}

fn build_demo_bundle(include_broken_tex: bool) -> Vec<u8> {
    let mut blobs = Vec::new();
    // Texture2D (3)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "HeroTex");
        b.extend_from_slice(&4i32.to_le_bytes());
        b.extend_from_slice(&[0, 0]);
        align4(&mut b);
        b.extend_from_slice(&2i32.to_le_bytes());
        b.extend_from_slice(&2i32.to_le_bytes());
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&(TextureFormat::RGBA32 as i32).to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&[1, 0, 0]);
        align4(&mut b);
        write_aligned_string(&mut b, "");
        b.push(0);
        align4(&mut b);
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&2i32.to_le_bytes());
        for v in [1i32, 1, 0, 0, 0, 0, 0, 1, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        align4(&mut b);
        b.extend_from_slice(&16i32.to_le_bytes());
        b.extend_from_slice(&[255u8; 16]);
        blobs.push((3, ClassIDType::Texture2D as i32, b));
    }
    if include_broken_tex {
        blobs.push((4, ClassIDType::Texture2D as i32, vec![0u8; 16]));
    }
    // Mesh (5)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "Tri");
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes());
        for f in [0.0f32, 0.5, 0.0, 1.0, 1.0, 1.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        for _ in 0..9 {
            b.extend_from_slice(&0i32.to_le_bytes());
        }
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
            if ch == 0 {
                b.extend_from_slice(&[0, 0, 0, 3]);
            } else {
                b.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
        b.extend_from_slice(&36i32.to_le_bytes());
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        align4(&mut b);
        for is_float in [true, true, true, true, false, false, false, true, false, false] {
            b.extend_from_slice(&0u32.to_le_bytes());
            if is_float {
                b.extend_from_slice(&0.0f32.to_le_bytes());
                b.extend_from_slice(&0.0f32.to_le_bytes());
            }
            b.extend_from_slice(&0i32.to_le_bytes());
            b.push(0);
            align4(&mut b);
        }
        b.extend_from_slice(&0u32.to_le_bytes());
        for f in [0.0f32; 6] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        for _ in 0..4 {
            b.extend_from_slice(&0i32.to_le_bytes());
        }
        b.extend_from_slice(&1.0f32.to_le_bytes());
        b.extend_from_slice(&1.0f32.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        write_aligned_string(&mut b, "");
        blobs.push((5, ClassIDType::Mesh as i32, b));
    }
    // Material (6)
    {
        let mut b = Vec::new();
        write_aligned_string(&mut b, "HeroMat");
        write_pptr_v5(&mut b, 0, 0);
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0);
        align4(&mut b);
        b.extend_from_slice(&(-1i32).to_le_bytes());
        for _ in 0..6 {
            b.extend_from_slice(&0i32.to_le_bytes());
        }
        blobs.push((6, ClassIDType::Material as i32, b));
    }
    // GameObject HeroRoot (10) + Transform (11) + MeshFilter (12) + MeshRenderer (13)
    {
        let mut b = Vec::new();
        b.extend_from_slice(&3i32.to_le_bytes());
        write_pptr_v5(&mut b, 0, 11);
        write_pptr_v5(&mut b, 0, 12);
        write_pptr_v5(&mut b, 0, 13);
        b.extend_from_slice(&0i32.to_le_bytes());
        write_aligned_string(&mut b, "HeroRoot");
        blobs.push((10, ClassIDType::GameObject as i32, b));
    }
    {
        let mut b = Vec::new();
        write_pptr_v5(&mut b, 0, 10);
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&0i32.to_le_bytes());
        write_pptr_v5(&mut b, 0, 0);
        blobs.push((11, ClassIDType::Transform as i32, b));
    }
    {
        let mut b = Vec::new();
        write_pptr_v5(&mut b, 0, 10);
        write_pptr_v5(&mut b, 0, 5);
        blobs.push((12, ClassIDType::MeshFilter as i32, b));
    }
    {
        let mut b = Vec::new();
        write_pptr_v5(&mut b, 0, 10);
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
        write_pptr_v5(&mut b, 0, 6);
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        write_pptr_v5(&mut b, 0, 0);
        write_pptr_v5(&mut b, 0, 0);
        write_pptr_v5(&mut b, 0, 0);
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i16.to_le_bytes());
        b.extend_from_slice(&0i16.to_le_bytes());
        align4(&mut b);
        blobs.push((13, ClassIDType::MeshRenderer as i32, b));
    }

    let sf = build_serialized_file(&blobs);
    let mut bi = Vec::new();
    bi.extend_from_slice(&[0u8; 16]);
    bi.extend_from_slice(&1i32.to_be_bytes());
    bi.extend_from_slice(&(sf.len() as u32).to_be_bytes());
    bi.extend_from_slice(&(sf.len() as u32).to_be_bytes());
    bi.extend_from_slice(&0u16.to_be_bytes()); // uncompressed
    bi.extend_from_slice(&1i32.to_be_bytes());
    bi.extend_from_slice(&0i64.to_be_bytes());
    bi.extend_from_slice(&(sf.len() as i64).to_be_bytes());
    bi.extend_from_slice(&4u32.to_be_bytes());
    bi.extend_from_slice(b"CAB-cli\0");

    let flags: u32 = archive_flags::BLOCKS_AND_DIRECTORY_INFO_COMBINED;
    let mut bundle = Vec::new();
    bundle.extend_from_slice(b"UnityFS\0");
    bundle.extend_from_slice(&7u32.to_be_bytes());
    bundle.extend_from_slice(b"5.x.x\0");
    bundle.extend_from_slice(b"2022.3.20f1\0");
    let size_pos = bundle.len();
    bundle.extend_from_slice(&0i64.to_be_bytes());
    bundle.extend_from_slice(&(bi.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&(bi.len() as u32).to_be_bytes());
    bundle.extend_from_slice(&flags.to_be_bytes());
    while bundle.len() % 16 != 0 {
        bundle.push(0);
    }
    bundle.extend_from_slice(&bi);
    bundle.extend_from_slice(&sf);
    let total_len = bundle.len() as i64;
    bundle[size_pos..size_pos + 8].copy_from_slice(&total_len.to_be_bytes());
    bundle
}

fn build_web_file(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut header = Vec::new();
    header.extend_from_slice(b"UnityWebData1.0\0");
    let head_len_pos = header.len();
    header.extend_from_slice(&0i32.to_le_bytes());
    let table_len: usize = entries.iter().map(|(p, _)| 12 + p.len()).sum();
    let head_len = header.len() + table_len;
    header[head_len_pos..head_len_pos + 4].copy_from_slice(&(head_len as i32).to_le_bytes());
    let mut offset = head_len as i32;
    let mut body = Vec::new();
    for (p, d) in entries {
        header.extend_from_slice(&offset.to_le_bytes());
        header.extend_from_slice(&(d.len() as i32).to_le_bytes());
        header.extend_from_slice(&(p.len() as i32).to_le_bytes());
        header.extend_from_slice(p.as_bytes());
        offset += d.len() as i32;
        body.extend_from_slice(d);
    }
    header.extend_from_slice(&body);
    header
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_assetstudio-cli"))
}

#[test]
fn cli_item_13_contracts_filters_types_flags_and_exit_codes() {
    let dir = TestDir::new("cli_contracts");
    let bundle_path = dir.path().join("demo.bundle");
    std::fs::write(&bundle_path, build_demo_bundle(false)).unwrap();

    // 1. Non-existent input -> non-zero exit code (2)
    let bad_in = cli()
        .arg(dir.path().join("missing.bundle"))
        .arg("-m")
        .arg("info")
        .output()
        .unwrap();
    assert_eq!(bad_in.status.code(), Some(2));

    // 2. -t material works WITHOUT --load-all
    let mat_info = cli()
        .arg(&bundle_path)
        .args(["-m", "info", "-t", "material"])
        .output()
        .unwrap();
    assert!(mat_info.status.success(), "stderr: {}", String::from_utf8_lossy(&mat_info.stderr));
    let stdout = String::from_utf8_lossy(&mat_info.stdout);
    assert!(stdout.contains("Material"), "expected Material in info output: {stdout}");

    // 3. --keep-sprite-size=false parses cleanly
    let keep_false = cli()
        .arg(&bundle_path)
        .args(["-m", "info", "--keep-sprite-size=false"])
        .output()
        .unwrap();
    assert!(keep_false.status.success());

    // 4. splitObjects honors --filter-by-text (0 match -> 0 written & exit 0; match -> writes HeroRoot.glb)
    let split_nomatch = dir.path().join("split_none");
    let st_none = cli()
        .arg(&bundle_path)
        .args(["-m", "splitObjects", "--glb", "--filter-by-text", "NoSuchRoot", "-o"])
        .arg(&split_nomatch)
        .output()
        .unwrap();
    assert!(st_none.status.success());
    assert!(!split_nomatch.join("HeroRoot").exists());

    let split_match = dir.path().join("split_hit");
    let st_hit = cli()
        .arg(&bundle_path)
        .args(["-m", "splitObjects", "--glb", "--filter-by-text", "HeroRoot", "-o"])
        .arg(&split_match)
        .output()
        .unwrap();
    assert!(st_hit.status.success());
    assert!(split_match.join("HeroRoot/HeroRoot.glb").is_file());

    // 5. Unsupported -t with splitObjects or live2d rejects before writing with exit 2
    let split_bad_t = dir.path().join("split_bad_t");
    let st_bad_t = cli()
        .arg(&bundle_path)
        .args(["-m", "splitObjects", "-t", "tex2d", "-o"])
        .arg(&split_bad_t)
        .output()
        .unwrap();
    assert_eq!(st_bad_t.status.code(), Some(2));
    assert!(!split_bad_t.exists());

    let l2d_bad_t = dir.path().join("l2d_bad_t");
    let st_l2d_t = cli()
        .arg(&bundle_path)
        .args(["-m", "live2d", "-t", "mesh", "-o"])
        .arg(&l2d_bad_t)
        .output()
        .unwrap();
    assert_eq!(st_l2d_t.status.code(), Some(2));
    assert!(!l2d_bad_t.exists());

    // 6. Partial export failure exits non-zero (1)
    let broken_bundle = dir.path().join("broken.bundle");
    std::fs::write(&broken_bundle, build_demo_bundle(true)).unwrap();
    let broken_out = dir.path().join("broken_out");
    let st_broken = cli()
        .arg(&broken_bundle)
        .args(["-m", "export", "-t", "tex2d", "-o"])
        .arg(&broken_out)
        .output()
        .unwrap();
    assert_eq!(st_broken.status.code(), Some(1));

    // 7. -m extract on a folder preserves subdirectories and skips existing without -r
    let web_dir = dir.path().join("archives/sub");
    std::fs::create_dir_all(&web_dir).unwrap();
    std::fs::write(
        web_dir.join("pack.web"),
        build_web_file(&[("a/name.txt", b"first"), ("b/name.txt", b"second")]),
    )
    .unwrap();
    let ext_out = dir.path().join("extracted");
    let st_ext1 = cli()
        .arg(dir.path().join("archives"))
        .args(["-m", "extract", "-o"])
        .arg(&ext_out)
        .output()
        .unwrap();
    assert!(st_ext1.status.success(), "stderr: {}", String::from_utf8_lossy(&st_ext1.stderr));
    let a_file = ext_out.join("sub/pack.web_unpacked/a/name.txt");
    let b_file = ext_out.join("sub/pack.web_unpacked/b/name.txt");
    assert_eq!(std::fs::read(&a_file).unwrap(), b"first");
    assert_eq!(std::fs::read(&b_file).unwrap(), b"second");

    // Re-extract without -r preserves user edit
    std::fs::write(&a_file, b"KEEP").unwrap();
    let st_ext2 = cli()
        .arg(dir.path().join("archives"))
        .args(["-m", "extract", "-o"])
        .arg(&ext_out)
        .output()
        .unwrap();
    assert!(st_ext2.status.success());
    assert_eq!(std::fs::read(&a_file).unwrap(), b"KEEP");
}

#[test]
fn cli_pass2_contracts_unrecognized_input_case_types_extract_xml_and_temp_cleanup() {
    let dir = TestDir::new("cli_pass2");
    let bundle_path = dir.path().join("demo.bundle");
    std::fs::write(&bundle_path, build_demo_bundle(false)).unwrap();
    let plain_txt = dir.path().join("README.md");
    std::fs::write(&plain_txt, b"# Not a Unity asset").unwrap();

    // 1. Plain non-Unity file with -m info must fail (non-zero exit)
    let st_readme = cli()
        .arg(&plain_txt)
        .args(["-m", "info"])
        .output()
        .unwrap();
    assert_eq!(st_readme.status.code(), Some(1));

    // 2. -t MeshFilter (explicit PascalCase type not in short alias table) matches MeshFilter
    let st_mf = cli()
        .arg(&bundle_path)
        .args(["-m", "info", "-t", "MeshFilter"])
        .output()
        .unwrap();
    assert!(st_mf.status.success(), "stderr: {}", String::from_utf8_lossy(&st_mf.stderr));
    let mf_out = String::from_utf8_lossy(&st_mf.stdout);
    assert!(
        mf_out.contains("MeshFilter") && mf_out.contains("Matched assets: 1"),
        "expected -t MeshFilter to preserve case and match 1 MeshFilter: {mf_out}"
    );

    // 3. -m extract rejects filtering flags with exit 2
    let st_ext_filter = cli()
        .arg(&bundle_path)
        .args(["-m", "extract", "--filter-by-text", "Hero", "-o"])
        .arg(dir.path().join("ext_bad"))
        .output()
        .unwrap();
    assert_eq!(st_ext_filter.status.code(), Some(2));

    // 4. -m extract on unsupported explicit single file fails with exit 1
    let st_ext_plain = cli()
        .arg(&plain_txt)
        .args(["-m", "extract", "-o"])
        .arg(dir.path().join("ext_plain"))
        .output()
        .unwrap();
    assert_eq!(st_ext_plain.status.code(), Some(1));

    // 5. -m xml refuses to overwrite existing assets.xml without -r, overwrites with -r
    let xml_dir = dir.path().join("xml_out");
    std::fs::create_dir_all(&xml_dir).unwrap();
    let xml_file = xml_dir.join("assets.xml");
    std::fs::write(&xml_file, b"EXISTING-XML").unwrap();
    let st_xml_no_r = cli()
        .arg(&bundle_path)
        .args(["-m", "xml", "-o"])
        .arg(&xml_dir)
        .output()
        .unwrap();
    assert_eq!(st_xml_no_r.status.code(), Some(1));
    assert_eq!(std::fs::read(&xml_file).unwrap(), b"EXISTING-XML");

    let st_xml_r = cli()
        .arg(&bundle_path)
        .args(["-m", "xml", "-r", "-o"])
        .arg(&xml_dir)
        .output()
        .unwrap();
    assert!(st_xml_r.status.success());
    assert!(std::fs::read_to_string(&xml_file).unwrap().contains("<Assets "));

    // 6. --decompress-to-disk temp cache file MUST be cleaned up even on CLI error exit (invalid regex)
    let tmp_cache = dir.path().join("isolated_tmp");
    std::fs::create_dir_all(&tmp_cache).unwrap();
    let st_bad_regex = cli()
        .env("TMPDIR", &tmp_cache)
        .env("TEMP", &tmp_cache)
        .env("TMP", &tmp_cache)
        .arg(&bundle_path)
        .args([
            "-m",
            "info",
            "--decompress-to-disk",
            "--filter-with-regex",
            "--filter-by-text",
            "[",
        ])
        .output()
        .unwrap();
    assert_eq!(st_bad_regex.status.code(), Some(2));
    let leaked: Vec<_> = std::fs::read_dir(&tmp_cache)
        .unwrap()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    assert!(
        leaked.is_empty(),
        "expected zero leaked --decompress-to-disk temp files on error exit, found: {leaked:?}"
    );
}
