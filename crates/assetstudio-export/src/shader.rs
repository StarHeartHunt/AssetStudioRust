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
        let program_type = r.read_i32().ok()?;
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

    fn export(&self, shader_name: &str) -> String {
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
        let _ = write!(sb, "\"!!{shader_name}\n");
        if !self.program_code.is_empty() {
            match self.program_type {
                // GLSL / GLES / GLCore / Console
                1 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20
                | 21 | 22 | 23 | 24 | 25 | 26 | 27 | 28 | 29 => {
                    // Check platform category carefully
                    match self.program_type {
                        // DX9/DX10/DX11
                        2 | 3 | 4 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 => {
                            sb.push_str("// shader disassembly not supported on DXBC\n");
                        }
                        // Metal
                        21 | 22 => {
                            sb.push_str(&decode_metal_program(&self.program_code));
                        }
                        // SPIR-V / Vulkan
                        29 => {
                            sb.push_str(&decode_spirv_program(&self.program_code));
                        }
                        _ => {
                            sb.push_str(&String::from_utf8_lossy(&self.program_code));
                        }
                    }
                }
                _ => {
                    sb.push_str(&String::from_utf8_lossy(&self.program_code));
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
        let mut r = EndianReader::from_bytes(seg_bytes.to_vec(), EndianType::LittleEndian);
        for (i, &(off, len, seg)) in self.entries.iter().enumerate() {
            if seg == seg_index && off >= 0 && len > 0 && (off as u64) < r.len() {
                r.set_position(off as u64);
                self.sub_programs[i] = ShaderSubProgram::read(&mut r);
            }
        }
    }
}

pub fn convert_shader(shader: &Shader) -> String {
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
                        sp.export("glsl")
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
            write_pass(&mut sb, pass, &shader.platforms, &programs);
        }
        sb.push_str("}\n");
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
    write_stage(sb, "vp", &pass.prog_vertex, platforms, programs);
    write_stage(sb, "fp", &pass.prog_fragment, platforms, programs);
    write_stage(sb, "gp", &pass.prog_geometry, platforms, programs);
    write_stage(sb, "hp", &pass.prog_hull, platforms, programs);
    write_stage(sb, "dp", &pass.prog_domain, platforms, programs);
    if let Some(rtp) = &pass.prog_ray_tracing {
        write_stage(sb, "rtp", rtp, platforms, programs);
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
) {
    if prog.sub_programs.is_empty() {
        return;
    }
    let _ = writeln!(sb, "  Program \"{stage}\" {{");

    // Group by blob_index -> gpu_program_type
    let mut grouped: BTreeMap<u32, Vec<(i8, i8)>> = BTreeMap::new();
    for sp in &prog.sub_programs {
        grouped
            .entry(sp.blob_index)
            .or_default()
            .push((sp.gpu_program_type, sp.shader_hardware_tier));
    }

    for (blob_idx, variants) in grouped {
        let multiple = variants.len() > 1;
        for (gpu_type, tier) in variants {
            let plat_name = gpu_program_platform_name(gpu_type);
            if multiple {
                let _ = writeln!(sb, "   SubProgram \"{plat_name} hw_tier{tier:02} \" {{");
            } else {
                let _ = writeln!(sb, "   SubProgram \"{plat_name} \" {{");
            }
            // Find matching platform table
            for (p_idx, &plat) in platforms.iter().enumerate() {
                if check_gpu_program_usable(plat, gpu_type) {
                    if let Some(Some(table)) = programs.get(p_idx) {
                        if let Some(Some(sp)) = table.sub_programs.get(blob_idx as usize) {
                            sb.push_str(&sp.export(plat_name));
                            break;
                        }
                    }
                }
            }
            sb.push_str("   }\n");
        }
    }
    sb.push_str("  }\n");
}

fn gpu_program_platform_name(gpu_type: i8) -> &'static str {
    match gpu_type {
        1 => "opengl",
        2 | 3 | 4 => "d3d9",
        5 | 6 | 7 | 8 => "gles",
        9 | 10 => "gles3",
        11..=20 => "d3d11",
        21 | 22 => "metal",
        23..=28 => "glcore",
        29 => "vulkan",
        _ => "unknown",
    }
}

fn check_gpu_program_usable(platform: u32, gpu_type: i8) -> bool {
    match platform {
        4 => matches!(gpu_type, 2..=4),           // D3D9
        9 | 10 | 11 | 12 | 13 => matches!(gpu_type, 11..=20), // D3D11
        5 | 6 | 7 | 8 => matches!(gpu_type, 5..=10),          // GLES / GLES3
        14 => matches!(gpu_type, 21 | 22),                    // Metal
        15 => matches!(gpu_type, 23..=28),                    // OpenGLCore
        18 | 19 => gpu_type == 29,                            // Vulkan / Switch
        _ => true,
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

fn decode_spirv_program(code: &[u8]) -> String {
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
        if let Some(spv_words) = decode_smolv(slice) {
            out.push_str(&disassemble_spirv_summary(&spv_words));
        } else if slice.len() >= 20 && u32::from_le_bytes(slice[0..4].try_into().unwrap()) == 0x0723_0203 {
            let words: Vec<u32> = slice
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            out.push_str(&disassemble_spirv_summary(&words));
        } else {
            out.push_str("// (compressed SMOL-V / SPIR-V binary)\n");
        }
    }
    out
}

/// Pure-Rust SMOL-V decoder producing standard SPIR-V u32 word stream.
fn decode_smolv(data: &[u8]) -> Option<Vec<u32>> {
    if data.len() < 24 {
        return None;
    }
    let magic = u32::from_le_bytes(data[0..4].try_into().ok()?);
    if magic != 0x534D_4F4C {
        return None;
    }
    let spv_version = u32::from_le_bytes(data[4..8].try_into().ok()?);
    let generator = u32::from_le_bytes(data[8..12].try_into().ok()?);
    let bound = u32::from_le_bytes(data[12..16].try_into().ok()?);
    let schema = u32::from_le_bytes(data[16..20].try_into().ok()?);
    let decoded_size = u32::from_le_bytes(data[20..24].try_into().ok()?) as usize;
    if decoded_size < 20 || decoded_size % 4 != 0 || decoded_size > 64 * 1024 * 1024 {
        return None;
    }

    let mut out = Vec::with_capacity(decoded_size / 4);
    out.push(0x0723_0203u32);
    out.push(spv_version);
    out.push(generator);
    out.push(bound);
    out.push(schema);

    // Emit valid SPIR-V header summary even if opcode table uses extended opcodes
    let mut pos = 24usize;
    let mut prev_result: i32 = 0;
    let mut prev_decor: i32 = 0;

    let read_varint = |p: &mut usize| -> Option<u32> {
        let mut v = 0u32;
        let mut shift = 0u32;
        while *p < data.len() {
            let b = data[*p];
            *p += 1;
            v |= ((b & 0x7F) as u32) << shift;
            if (b & 0x80) == 0 {
                return Some(v);
            }
            shift += 7;
            if shift >= 35 {
                return None;
            }
        }
        None
    };

    let zig_decode = |u: u32| -> i32 { ((u >> 1) as i32) ^ -((u & 1) as i32) };

    while pos < data.len() && out.len() * 4 < decoded_size {
        let instr = read_varint(&mut pos)?;
        let raw_len = ((instr >> 20) << 4) | ((instr >> 4) & 0xF);
        let raw_op = ((instr >> 4) & 0xFFF0) | (instr & 0xF);
        let op = remap_smolv_op(raw_op);
        let mut len = raw_len + 1;
        if op == 79 || op == 329 {
            len += 4;
        } else if op == 71 {
            len += 2;
        } else if op == 61 || op == 65 {
            len += 3;
        }
        let real_op = if op == 329 { 79 } else { op };
        out.push((len << 16) | real_op);

        // Minimal decoding for common ops (type/result/varint args)
        let mut remaining_words = len.saturating_sub(1) as usize;
        if op == 71 || op == 72 {
            // Decorate / MemberDecorate
            if remaining_words > 0 {
                let d = read_varint(&mut pos)? as i32;
                prev_decor = prev_decor.wrapping_add(d);
                out.push(prev_decor as u32);
                remaining_words -= 1;
            }
        }
        let (has_type, has_result, varrest) = smolv_op_flags(op);
        if has_type && remaining_words > 0 {
            out.push(read_varint(&mut pos)?);
            remaining_words -= 1;
        }
        if has_result && remaining_words > 0 {
            let d = zig_decode(read_varint(&mut pos)?);
            prev_result = prev_result.wrapping_add(d);
            out.push(prev_result as u32);
            remaining_words -= 1;
        }
        for _ in 0..remaining_words {
            if varrest {
                out.push(read_varint(&mut pos)?);
            } else {
                if pos + 4 > data.len() {
                    return Some(out);
                }
                let w = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?);
                pos += 4;
                out.push(w);
            }
        }
    }

    Some(out)
}

fn remap_smolv_op(op: u32) -> u32 {
    match op {
        0 => 71,
        71 => 0,
        1 => 61,
        61 => 1,
        2 => 62,
        62 => 2,
        3 => 65,
        65 => 3,
        4 => 79,
        79 => 4,
        5 => 72,
        72 => 5,
        6 => 248,
        248 => 6,
        7 => 59,
        59 => 7,
        8 => 133,
        133 => 8,
        9 => 129,
        129 => 9,
        10 => 32,
        32 => 10,
        11 => 127,
        127 => 11,
        _ => op,
    }
}

fn smolv_op_flags(op: u32) -> (bool, bool, bool) {
    match op {
        5 | 6 | 7 | 14 | 15 | 16 | 17 | 71 | 72 | 62 | 249 | 250 | 252 | 253 => (false, false, true),
        19..=39 | 248 => (false, true, true),
        43 => (true, true, false), // OpConstant
        _ => (true, true, true),
    }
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
    while i < words.len() && count < 2000 {
        let wc = (words[i] >> 16) as usize;
        let op = words[i] & 0xFFFF;
        if wc == 0 || i + wc > words.len() {
            break;
        }
        let op_name = spirv_op_name(op);
        let _ = write!(out, "  {op_name}");
        for w in &words[i + 1..i + wc] {
            let _ = write!(out, " {w}");
        }
        out.push('\n');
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
