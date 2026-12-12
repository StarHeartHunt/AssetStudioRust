use crate::smolv::decode_smolv;
use assetstudio_core::classes::shader::{
    FloatVal, SerializedPass, SerializedProgram, SerializedProperty, SerializedShaderState, Shader,
};
use assetstudio_core::io::{EndianReader, EndianType};
use assetstudio_core::unity_version::UnityVersion;
use regex::Regex;
use std::collections::BTreeMap;
use std::fmt::Write;

const HEADER_COMMENT: &str = "//////////////////////////////////////////\n\
//\n\
// NOTE: This is *not* a valid shader file\n\
//\n\
///////////////////////////////////////////\n";

struct ShaderSubProgram {
    program_type: i32,
    keywords: Vec<String>,
    local_keywords: Vec<String>,
    program_code: Vec<u8>,
}

impl ShaderSubProgram {
    fn read(r: &mut EndianReader) -> Option<Self> {
        let version = r.read_i32().ok()?;
        // Sanity check so Unity 2022+ parameter blobs (e.g. PGlobals) are skipped cleanly
        if !(201500000..=209999999).contains(&version) {
            return None;
        }
        let program_type = r.read_i32().ok()?;
        if !(0..=64).contains(&program_type) {
            return None;
        }
        r.skip(12).ok()?;
        if version >= 201608170 {
            r.skip(4).ok()?;
        }
        let kw_cnt = r.read_checked_count(4).ok()?;
        let mut keywords = Vec::with_capacity(kw_cnt);
        for _ in 0..kw_cnt {
            keywords.push(r.read_aligned_string(true).ok()?);
        }
        let mut local_keywords = Vec::new();
        if (201806140..202012090).contains(&version) {
            let lkw_cnt = r.read_checked_count(4).ok()?;
            local_keywords.reserve(lkw_cnt);
            for _ in 0..lkw_cnt {
                local_keywords.push(r.read_aligned_string(true).ok()?);
            }
        }
        let program_code = r.read_byte_array().ok()?;
        r.align4();
        Some(Self {
            program_type,
            keywords,
            local_keywords,
            program_code,
        })
    }

    fn export(&self, _shader_name: &str, spirv_target: SpirvDecompileTarget) -> String {
        let mut sb = String::new();
        if !self.keywords.is_empty() {
            sb.push_str("Keywords { ");
            for kw in &self.keywords {
                let _ = write!(sb, "\"{kw}\" ");
            }
            sb.push_str("}\n");
        }
        if !self.local_keywords.is_empty() {
            sb.push_str("Local Keywords { ");
            for kw in &self.local_keywords {
                let _ = write!(sb, "\"{kw}\" ");
            }
            sb.push_str("}\n");
        }
        sb.push('"');
        if !self.program_code.is_empty() {
            // ShaderGpuProgramType enum matching Unity / AssetStudioMod 1:1
            match self.program_type {
                // GLLegacy (1), GLES31AEP (2), GLES31 (3), GLES3 (4), GLES (5), GLCore32..43 (6..=8)
                1..=8 => {
                    sb.push_str(&String::from_utf8_lossy(&self.program_code));
                }
                // DX9 (9..=12), DX10Level9 (13..=14), DX11 (15..=22)
                9..=22 => {
                    sb.push_str("// shader disassembly not supported on DXBC");
                }
                // MetalVS (23), MetalFS (24)
                23 | 24 => {
                    sb.push_str(&decode_metal_program(&self.program_code));
                }
                // SPIR-V / Vulkan (25)
                25 => {
                    sb.push_str(&decode_spirv_program(&self.program_code, spirv_target));
                }
                // ConsoleVS..ConsoleGS (26..=30)
                26..=30 => {
                    sb.push_str(&String::from_utf8_lossy(&self.program_code));
                }
                other => {
                    let _ = write!(sb, "// shader disassembly not supported on gpu program type {other}");
                }
            }
        }
        sb.push_str("\"\n");
        sb
    }
}

struct ShaderProgramTable {
    entries: Vec<(i32, i32, i32)>, // (offset, length, segment)
    sub_programs: Vec<Option<ShaderSubProgram>>,
}

impl ShaderProgramTable {
    fn new(seg0: &[u8], version: &UnityVersion) -> Option<Self> {
        let mut r = EndianReader::from_bytes(seg0.to_vec(), EndianType::LittleEndian);
        let cnt = r.read_checked_count(8).ok()?;
        let mut entries = Vec::with_capacity(cnt);
        let has_segment = version.ge_tuple2(2019, 3);
        for _ in 0..cnt {
            let offset = r.read_i32().ok()?;
            let length = r.read_i32().ok()?;
            let segment = if has_segment { r.read_i32().ok()? } else { 0 };
            entries.push((offset, length, segment));
        }
        let sub_programs = (0..cnt).map(|_| None).collect();
        let mut table = Self {
            entries,
            sub_programs,
        };
        table.read_segment(seg0, 0);
        Some(table)
    }

    fn read_segment(&mut self, seg_bytes: &[u8], seg_index: i32) {
        for (i, &(off, len, seg)) in self.entries.iter().enumerate() {
            if seg == seg_index && off >= 0 && len > 0 {
                let start = off as usize;
                let end = start.saturating_add(len as usize);
                if end <= seg_bytes.len() {
                    let mut r = EndianReader::from_bytes(
                        seg_bytes[start..end].to_vec(),
                        EndianType::LittleEndian,
                    );
                    self.sub_programs[i] = ShaderSubProgram::read(&mut r);
                }
            }
        }
    }
}

pub fn convert_shader(shader: &Shader) -> String {
    convert_shader_with_target(shader, SpirvDecompileTarget::Glsl)
}

pub fn convert_shader_with_target(shader: &Shader, spirv_target: SpirvDecompileTarget) -> String {
    // 1. Unity < 5.3
    if shader.sub_program_blob.is_empty() && shader.compressed_blob.is_empty() {
        let mut out = String::from(HEADER_COMMENT);
        out.push_str(&String::from_utf8_lossy(&shader.script));
        return out;
    }

    // 2. Unity 5.3 - 5.4
    if !shader.sub_program_blob.is_empty() {
        let mut out = String::from(HEADER_COMMENT);
        let script = String::from_utf8_lossy(&shader.script);
        if let Ok(decompressed) =
            lz4_flex::block::decompress(&shader.sub_program_blob, shader.decompressed_size as usize)
        {
            if let Some(table) = ShaderProgramTable::new(&decompressed, &shader.version) {
                let re = Regex::new(r"GpuProgramIndex (\d+)").unwrap();
                let replaced = re.replace_all(&script, |caps: &regex::Captures<'_>| {
                    let idx = caps[1].parse::<usize>().unwrap_or(usize::MAX);
                    if let Some(Some(sp)) = table.sub_programs.get(idx) {
                        sp.export("glsl", spirv_target)
                    } else {
                        caps[0].to_string()
                    }
                });
                out.push_str(&replaced);
                return out;
            }
        }
        out.push_str(&script);
        return out;
    }

    // 3. Unity 5.5+ SerializedShader
    let Some(pf) = &shader.parsed_form else {
        return "// Serialized Shader can't be read".to_string();
    };

    // Decompress per-platform ShaderProgram tables
    let mut programs: Vec<Option<ShaderProgramTable>> = Vec::with_capacity(shader.platforms.len());
    for i in 0..shader.platforms.len() {
        let mut table: Option<ShaderProgramTable> = None;
        let seg_count = shader.offsets.get(i).map(|v| v.len()).unwrap_or(0);
        for j in 0..seg_count {
            let off = shader.offsets[i][j] as usize;
            let clen = shader.compressed_lengths[i][j] as usize;
            let dlen = shader.decompressed_lengths[i][j] as usize;
            if off + clen <= shader.compressed_blob.len() && dlen > 0 {
                if let Ok(decomp) =
                    lz4_flex::block::decompress(&shader.compressed_blob[off..off + clen], dlen)
                {
                    if j == 0 {
                        table = ShaderProgramTable::new(&decomp, &shader.version);
                    } else if let Some(t) = &mut table {
                        t.read_segment(&decomp, j as i32);
                    }
                }
            }
        }
        programs.push(table);
    }

    let mut sb = String::from(HEADER_COMMENT);
    let _ = writeln!(sb, "Shader \"{}\" {{", pf.name);
    sb.push_str("Properties {\n");
    for prop in &pf.prop_info {
        write_property(&mut sb, prop);
    }
    sb.push_str("}\n");

    for sub in &pf.sub_shaders {
        sb.push_str("SubShader {\n");
        if sub.lod != 0 {
            let _ = writeln!(sb, " LOD {}", sub.lod);
        }
        write_tags(&mut sb, &sub.tags, 1);
        for pass in &sub.passes {
            write_pass(&mut sb, pass, &shader.platforms, &programs, spirv_target);
        }
        sb.push_str("}\n");
    }

    // Fallback: if passes had no inline subprogram references but platform blobs decoded subprograms, emit them.
    if !sb.contains("SubProgram \"") {
        for (p_idx, &plat) in shader.platforms.iter().enumerate() {
            if let Some(Some(table)) = programs.get(p_idx) {
                let plat_name = get_platform_string(plat);
                for (blob_idx, sp_opt) in table.sub_programs.iter().enumerate() {
                    if let Some(sp) = sp_opt {
                        let _ = writeln!(sb, "// Platform {plat_name} SubProgram #{blob_idx}");
                        sb.push_str(&sp.export(plat_name, spirv_target));
                    }
                }
            }
        }
    }

    if !pf.fallback_name.is_empty() {
        let _ = writeln!(sb, "Fallback \"{}\"", pf.fallback_name);
    }
    if !pf.custom_editor_name.is_empty() {
        let _ = writeln!(sb, "CustomEditor \"{}\"", pf.custom_editor_name);
    }
    sb.push_str("}\n");
    sb
}

fn write_property(sb: &mut String, p: &SerializedProperty) {
    sb.push(' ');
    for attr in &p.attributes {
        let _ = write!(sb, "[{attr}] ");
    }
    let _ = write!(sb, "{} (\"{}\", ", p.name, p.description);
    match p.prop_type {
        0 => {
            let _ = writeln!(
                sb,
                "Color) = ({},{},{},{})",
                p.def_value[0], p.def_value[1], p.def_value[2], p.def_value[3]
            );
        }
        1 => {
            let _ = writeln!(
                sb,
                "Vector) = ({},{},{},{})",
                p.def_value[0], p.def_value[1], p.def_value[2], p.def_value[3]
            );
        }
        2 => {
            let _ = writeln!(sb, "Float) = {}", p.def_value[0]);
        }
        3 => {
            let _ = writeln!(
                sb,
                "Range({}, {})) = {}",
                p.def_value[1], p.def_value[2], p.def_value[0]
            );
        }
        4 => {
            let dim = match p.def_texture_dim {
                2 => "2D",
                3 => "3D",
                4 => "Cube",
                5 => "2DArray",
                6 => "CubeArray",
                _ => "any",
            };
            let _ = writeln!(sb, "{dim}) = \"{}\" {{ }}", p.def_texture_name);
        }
        5 => {
            let _ = writeln!(sb, "Int) = {}", p.def_value[0] as i32);
        }
        _ => {
            let _ = writeln!(sb, "Float) = {}", p.def_value[0]);
        }
    }
}

fn write_tags(sb: &mut String, tags: &[(String, String)], indent: usize) {
    if tags.is_empty() {
        return;
    }
    for _ in 0..indent {
        sb.push(' ');
    }
    sb.push_str("Tags { ");
    for (k, v) in tags {
        let _ = write!(sb, "\"{k}\"=\"{v}\" ");
    }
    sb.push_str("}\n");
}

fn write_pass(
    sb: &mut String,
    pass: &SerializedPass,
    platforms: &[u32],
    programs: &[Option<ShaderProgramTable>],
    spirv_target: SpirvDecompileTarget,
) {
    match pass.pass_type {
        1 => {
            let _ = writeln!(sb, " UsePass \"{}\"", pass.use_name);
            return;
        }
        2 => {
            let _ = writeln!(sb, " GrabPass {{ \"{}\" }}", pass.texture_name);
            return;
        }
        _ => {}
    }
    sb.push_str(" Pass {\n");
    if !pass.name.is_empty() {
        let _ = writeln!(sb, "  Name \"{}\"", pass.name);
    }
    write_tags(sb, &pass.tags, 2);
    write_state(sb, &pass.state);
    write_stage(sb, "vp", &pass.prog_vertex, platforms, programs, spirv_target);
    write_stage(sb, "fp", &pass.prog_fragment, platforms, programs, spirv_target);
    write_stage(sb, "gp", &pass.prog_geometry, platforms, programs, spirv_target);
    write_stage(sb, "hp", &pass.prog_hull, platforms, programs, spirv_target);
    write_stage(sb, "dp", &pass.prog_domain, platforms, programs, spirv_target);
    if let Some(rtp) = &pass.prog_ray_tracing {
        write_stage(sb, "rtp", rtp, platforms, programs, spirv_target);
    }
    sb.push_str(" }\n");
}

fn format_float_val(fv: &FloatVal) -> String {
    if !fv.name.is_empty() {
        format!("[{}]", fv.name)
    } else {
        format!("{}", fv.val)
    }
}

fn write_state(sb: &mut String, st: &SerializedShaderState) {
    if !st.name.is_empty() {
        let _ = writeln!(sb, "  Name \"{}\"", st.name);
    }
    if st.lod != 0 {
        let _ = writeln!(sb, "  LOD {}", st.lod);
    }
    write_tags(sb, &st.tags, 2);
    if st.z_write.val == 0.0 || !st.z_write.name.is_empty() {
        let _ = writeln!(sb, "  ZWrite {}", if !st.z_write.name.is_empty() { format!("[{}]", st.z_write.name) } else { "Off".to_string() });
    }
    if st.culling.val != 2.0 || !st.culling.name.is_empty() {
        let cull_str = if !st.culling.name.is_empty() {
            format!("[{}]", st.culling.name)
        } else {
            match st.culling.val as i32 {
                0 => "Off".to_string(),
                1 => "Front".to_string(),
                _ => "Back".to_string(),
            }
        };
        let _ = writeln!(sb, "  Cull {cull_str}");
    }
    if st.z_test.val != 4.0 && st.z_test.val != 0.0 || !st.z_test.name.is_empty() {
        let _ = writeln!(sb, "  ZTest {}", format_float_val(&st.z_test));
    }
    if let Some(rt0) = st.rt_blend.first() {
        if rt0.src_blend.val != 1.0 || rt0.dest_blend.val != 0.0 {
            let _ = writeln!(
                sb,
                "  Blend {} {}",
                format_float_val(&rt0.src_blend),
                format_float_val(&rt0.dest_blend)
            );
        }
        let mask = rt0.col_mask.val as i32;
        if mask != 15 && rt0.col_mask.name.is_empty() {
            let mut m = String::new();
            if (mask & 2) != 0 {
                m.push('R');
            }
            if (mask & 4) != 0 {
                m.push('G');
            }
            if (mask & 8) != 0 {
                m.push('B');
            }
            if (mask & 1) != 0 {
                m.push('A');
            }
            if m.is_empty() {
                m.push('0');
            }
            let _ = writeln!(sb, "  ColorMask {m}");
        }
    }
    if st.gpu_program_id != 0 {
        let _ = writeln!(sb, "  GpuProgramID {}", st.gpu_program_id);
    }
}

fn write_stage(
    sb: &mut String,
    stage: &str,
    prog: &SerializedProgram,
    platforms: &[u32],
    programs: &[Option<ShaderProgramTable>],
    spirv_target: SpirvDecompileTarget,
) {
    // Support both legacy m_SubPrograms and Unity 2021.3 / 2022.1+ m_PlayerSubPrograms
    let flattened: Vec<(u32, i8, i8)> = if !prog.sub_programs.is_empty() {
        prog.sub_programs
            .iter()
            .map(|sp| (sp.blob_index, sp.gpu_program_type, sp.shader_hardware_tier))
            .collect()
    } else {
        prog.player_sub_programs
            .iter()
            .enumerate()
            .flat_map(|(tier, list)| {
                list.iter()
                    .map(move |sp| (sp.blob_index, sp.gpu_program_type, tier as i8))
            })
            .collect()
    };

    if flattened.is_empty() {
        return;
    }
    let _ = writeln!(sb, "  Program \"{stage}\" {{");

    // Group by (blob_index, gpu_program_type) matching AssetStudioMod ShaderConverter.cs
    let mut grouped: BTreeMap<(u32, i8), Vec<i8>> = BTreeMap::new();
    for (blob_idx, gpu_type, tier) in flattened {
        grouped.entry((blob_idx, gpu_type)).or_default().push(tier);
    }

    for ((blob_idx, gpu_type), tiers) in grouped {
        let is_tier = tiers.len() > 1;
        for (p_idx, &plat) in platforms.iter().enumerate() {
            if check_gpu_program_usable(plat, gpu_type) {
                let plat_name = get_platform_string(plat);
                for &tier in &tiers {
                    if is_tier {
                        let _ = writeln!(sb, "   SubProgram \"{plat_name} hw_tier{tier:02} \" {{");
                    } else {
                        let _ = writeln!(sb, "   SubProgram \"{plat_name} \" {{");
                    }
                    if let Some(Some(table)) = programs.get(p_idx) {
                        if let Some(Some(sp)) = table.sub_programs.get(blob_idx as usize) {
                            sb.push_str(&sp.export(plat_name, spirv_target));
                        }
                    }
                    sb.push_str("   }\n");
                }
                break;
            }
        }
    }
    sb.push_str("  }\n");
}

fn get_platform_string(platform: u32) -> &'static str {
    match platform {
        0 => "openGL",
        1 => "d3d9",
        2 => "xbox360",
        3 => "ps3",
        4 => "d3d11",
        5 => "gles",
        6 => "glesdesktop",
        7 => "flash",
        8 => "d3d11_9x",
        9 => "gles3",
        10 => "psp2",
        11 => "ps4",
        12 | 21 => "xboxone",
        13 => "psm",
        14 => "metal",
        15 => "glcore",
        16 => "n3ds",
        17 => "wiiu",
        18 => "vulkan",
        19 => "switch",
        20 => "xboxone_d3d12",
        22 => "xbox_scarlett",
        23 => "ps5",
        24 => "ps5_nggc",
        _ => "unknown",
    }
}

fn check_gpu_program_usable(platform: u32, gpu_type: i8) -> bool {
    match platform {
        0 => gpu_type == 1,                        // GL -> GLLegacy
        1 => matches!(gpu_type, 9..=12),           // D3D9 -> DX9
        4 => matches!(gpu_type, 15..=22),          // D3D11 -> DX11
        5 => gpu_type == 5,                        // GLES20 -> GLES
        8 => matches!(gpu_type, 13 | 14),          // D3D11_9x -> DX10Level9
        9 => matches!(gpu_type, 2..=4),            // GLES3Plus -> GLES31AEP / GLES31 / GLES3
        14 => matches!(gpu_type, 23 | 24),         // Metal -> MetalVS / MetalFS
        15 => matches!(gpu_type, 6..=8),           // OpenGLCore -> GLCore32..43
        18 => gpu_type == 25,                      // Vulkan -> SPIRV
        2 | 3 | 10 | 11 | 12 | 16 | 17 | 19 | 20 | 21 | 22 | 23 => matches!(gpu_type, 26..=30),
        24 => gpu_type == 32,                      // PS5NGGC
        _ => false,
    }
}

fn decode_metal_program(code: &[u8]) -> String {
    let mut r = EndianReader::from_bytes(code.to_vec(), EndianType::LittleEndian);
    if let Ok(fourcc) = r.read_u32() {
        if fourcc == 0xF00D_CAFE {
            if let Ok(off) = r.read_i32() {
                if off >= 0 && (off as u64) < r.len() {
                    r.set_position(off as u64);
                }
            }
        } else {
            r.set_position(0);
        }
    }
    let entry_name = r.read_string_to_null(256).unwrap_or_default();
    let rest = r.read_bytes(r.remaining() as usize).unwrap_or_default();
    format!("// Metal Entry: {entry_name}\n{}", String::from_utf8_lossy(&rest))
}

fn decode_spirv_program(code: &[u8], target: SpirvDecompileTarget) -> String {
    let mut r = EndianReader::from_bytes(code.to_vec(), EndianType::LittleEndian);
    let _req = match r.read_i32() {
        Ok(v) => v,
        Err(_) => return "// invalid SPIR-V snippet header\n".to_string(),
    };
    let mut min_offset = r.len() as i32;
    let mut snippets = Vec::new();
    for _ in 0..5 {
        if r.position() as i32 >= min_offset || r.remaining() < 8 {
            break;
        }
        let Ok(offset) = r.read_i32() else { break };
        let Ok(size) = r.read_i32() else { break };
        if size > 0 && offset >= 0 {
            min_offset = min_offset.min(offset);
            snippets.push((offset as usize, size as usize));
        }
    }

    let mut out = String::new();
    for (idx, (off, sz)) in snippets.into_iter().enumerate() {
        if off + sz > code.len() {
            continue;
        }
        let slice = &code[off..off + sz];
        let _ = writeln!(out, "// SPIR-V Snippet #{idx} ({sz} bytes)");
        let spv_words = if let Some(words) = decode_smolv(slice) {
            Some(words)
        } else if slice.len() >= 20
            && slice.len() % 4 == 0
            && u32::from_le_bytes(slice[0..4].try_into().unwrap()) == 0x0723_0203
        {
            Some(
                slice
                    .chunks_exact(4)
                    .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect(),
            )
        } else {
            None
        };

        if let Some(words) = spv_words {
            out.push_str(&decompile_spirv_words(&words, target));
        } else {
            out.push_str("// (unrecognized SMOL-V / SPIR-V binary)\n");
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpirvDecompileTarget {
    Glsl,
    Hlsl,
    Wgsl,
    SpirvAsm,
}

/// Decompiles a SPIR-V word stream into readable high-level GLSL / HLSL / WGSL via pure-Rust `naga`,
/// gracefully falling back to SPIR-V disassembly if the shader uses unsupported vendor extensions.
pub fn decompile_spirv_words(words: &[u32], preferred: SpirvDecompileTarget) -> String {
    if preferred == SpirvDecompileTarget::SpirvAsm {
        return disassemble_spirv_summary(words);
    }

    match try_decompile_with_naga(words, preferred) {
        Ok(src) => src,
        Err(err) => {
            let mut fallback = format!("// Naga decompilation fallback ({err})\n");
            fallback.push_str(&disassemble_spirv_summary(words));
            fallback
        }
    }
}

fn try_decompile_with_naga(
    words: &[u32],
    preferred: SpirvDecompileTarget,
) -> std::result::Result<String, String> {
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for &w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }

    let spv_opts = naga::front::spv::Options {
        adjust_coordinate_space: false,
        strict_capabilities: false,
        block_ctx_dump_prefix: None,
    };
    let module =
        naga::front::spv::parse_u8_slice(&bytes, &spv_opts).map_err(|e| format!("spv-in: {e}"))?;

    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::empty(),
        naga::valid::Capabilities::all(),
    );
    let info = validator
        .validate(&module)
        .map_err(|e| format!("validate: {e}"))?;

    let order = match preferred {
        SpirvDecompileTarget::Glsl => [
            SpirvDecompileTarget::Glsl,
            SpirvDecompileTarget::Hlsl,
            SpirvDecompileTarget::Wgsl,
        ],
        SpirvDecompileTarget::Hlsl => [
            SpirvDecompileTarget::Hlsl,
            SpirvDecompileTarget::Glsl,
            SpirvDecompileTarget::Wgsl,
        ],
        SpirvDecompileTarget::Wgsl => [
            SpirvDecompileTarget::Wgsl,
            SpirvDecompileTarget::Glsl,
            SpirvDecompileTarget::Hlsl,
        ],
        SpirvDecompileTarget::SpirvAsm => return Ok(disassemble_spirv_summary(words)),
    };

    let mut last_err = String::new();
    for target in order {
        let res = match target {
            SpirvDecompileTarget::Glsl => emit_naga_glsl(&module, &info),
            SpirvDecompileTarget::Hlsl => emit_naga_hlsl(&module, &info),
            SpirvDecompileTarget::Wgsl => emit_naga_wgsl(&module, &info),
            SpirvDecompileTarget::SpirvAsm => Ok(disassemble_spirv_summary(words)),
        };
        match res {
            Ok(code) => return Ok(code),
            Err(e) => last_err = e,
        }
    }

    Err(last_err)
}

fn emit_naga_glsl(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
) -> std::result::Result<String, String> {
    if module.entry_points.is_empty() {
        return Err("no entry points".into());
    }
    let glsl_opts = naga::back::glsl::Options {
        version: naga::back::glsl::Version::Desktop(450),
        writer_flags: naga::back::glsl::WriterFlags::empty(),
        binding_map: Default::default(),
        zero_initialize_workgroup_memory: false,
    };
    let mut out = String::new();
    for (idx, ep) in module.entry_points.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let mut ep_src = String::new();
        let pipe_opts = naga::back::glsl::PipelineOptions {
            shader_stage: ep.stage,
            entry_point: ep.name.clone(),
            multiview: None,
        };
        let mut writer = naga::back::glsl::Writer::new(
            &mut ep_src,
            module,
            info,
            &glsl_opts,
            &pipe_opts,
            naga::proc::BoundsCheckPolicies::default(),
        )
        .map_err(|e| format!("glsl-out init: {e}"))?;
        writer
            .write()
            .map_err(|e| format!("glsl-out write: {e}"))?;
        let _ = writeln!(out, "// Decompiled from SPIR-V to GLSL via Naga ({:?}: {})", ep.stage, ep.name);
        out.push_str(&ep_src);
    }
    Ok(out)
}

fn emit_naga_hlsl(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
) -> std::result::Result<String, String> {
    let mut src = String::new();
    let hlsl_opts = naga::back::hlsl::Options {
        shader_model: naga::back::hlsl::ShaderModel::V5_1,
        ..Default::default()
    };
    let pipe_opts = naga::back::hlsl::PipelineOptions::default();
    let mut writer = naga::back::hlsl::Writer::new(&mut src, &hlsl_opts, &pipe_opts);
    writer
        .write(module, info, None)
        .map_err(|e| format!("hlsl-out: {e}"))?;
    Ok(format!("// Decompiled from SPIR-V to HLSL via Naga\n{src}"))
}

fn emit_naga_wgsl(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
) -> std::result::Result<String, String> {
    let src = naga::back::wgsl::write_string(module, info, naga::back::wgsl::WriterFlags::empty())
        .map_err(|e| format!("wgsl-out: {e}"))?;
    Ok(format!("// Decompiled from SPIR-V to WGSL via Naga\n{src}"))
}

fn decode_spv_string(words: &[u32]) -> String {
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for &w in words {
        for b in w.to_le_bytes() {
            if b == 0 {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
            bytes.push(b);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn disassemble_spirv_summary(words: &[u32]) -> String {
    if words.len() < 5 {
        return "// Empty SPIR-V module\n".to_string();
    }
    let ver_maj = (words[1] >> 16) & 0xFF;
    let ver_min = (words[1] >> 8) & 0xFF;
    let mut out = format!(
        "; SPIR-V\n; Version: {ver_maj}.{ver_min}\n; Generator: {:#X}\n; Bound: {}\n; Schema: {}\n",
        words[2], words[3], words[4]
    );
    let mut i = 5usize;
    let mut count = 0usize;
    while i < words.len() && count < 4000 {
        let wc = (words[i] >> 16) as usize;
        let op = words[i] & 0xFFFF;
        if wc == 0 || i + wc > words.len() {
            break;
        }
        let op_name = spirv_op_name(op);
        let operands = &words[i + 1..i + wc];
        match op {
            5 if operands.len() >= 2 => {
                // OpName target "name"
                let _ = writeln!(out, "  OpName %{} \"{}\"", operands[0], decode_spv_string(&operands[1..]));
            }
            6 if operands.len() >= 3 => {
                // OpMemberName type member "name"
                let _ = writeln!(
                    out,
                    "  OpMemberName %{} {} \"{}\"",
                    operands[0],
                    operands[1],
                    decode_spv_string(&operands[2..])
                );
            }
            7 if operands.len() >= 2 => {
                let _ = writeln!(out, "  %{} = OpString \"{}\"", operands[0], decode_spv_string(&operands[1..]));
            }
            11 if operands.len() >= 2 => {
                let _ = writeln!(
                    out,
                    "  %{} = OpExtInstImport \"{}\"",
                    operands[0],
                    decode_spv_string(&operands[1..])
                );
            }
            15 if operands.len() >= 3 => {
                let _ = writeln!(
                    out,
                    "  OpEntryPoint {} %{} \"{}\"",
                    operands[0],
                    operands[1],
                    decode_spv_string(&operands[2..])
                );
            }
            _ => {
                let _ = write!(out, "  {op_name}");
                for w in operands {
                    let _ = write!(out, " {w}");
                }
                out.push('\n');
            }
        }
        i += wc;
        count += 1;
    }
    out
}

fn spirv_op_name(op: u32) -> &'static str {
    match op {
        0 => "OpNop",
        5 => "OpName",
        6 => "OpMemberName",
        11 => "OpExtInstImport",
        14 => "OpMemoryModel",
        15 => "OpEntryPoint",
        16 => "OpExecutionMode",
        17 => "OpCapability",
        19 => "OpTypeVoid",
        20 => "OpTypeBool",
        21 => "OpTypeInt",
        22 => "OpTypeFloat",
        23 => "OpTypeVector",
        24 => "OpTypeMatrix",
        25 => "OpTypeImage",
        26 => "OpTypeSampler",
        27 => "OpTypeSampledImage",
        28 => "OpTypeArray",
        30 => "OpTypeStruct",
        32 => "OpTypePointer",
        33 => "OpTypeFunction",
        43 => "OpConstant",
        44 => "OpConstantComposite",
        54 => "OpFunction",
        56 => "OpFunctionEnd",
        59 => "OpVariable",
        61 => "OpLoad",
        62 => "OpStore",
        65 => "OpAccessChain",
        71 => "OpDecorate",
        72 => "OpMemberDecorate",
        79 => "OpVectorShuffle",
        80 => "OpCompositeConstruct",
        81 => "OpCompositeExtract",
        129 => "OpFAdd",
        131 => "OpFSub",
        133 => "OpFMul",
        136 => "OpFDiv",
        148 => "OpDot",
        248 => "OpLabel",
        253 => "OpReturn",
        _ => "OpUnknown",
    }
}
