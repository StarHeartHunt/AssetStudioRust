use assetstudio_core::classes::{MonoBehaviour, MonoScript, ObjectKey, ParsedObject};
use assetstudio_core::typetree::{ALIGN_BYTES_FLAG, TYPE_FLAG_IS_ARRAY, TypeTree, TypeTreeNode};
use assetstudio_core::{AssetsManager, UnityVersion};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use unity_typetree_gen::AssemblyTypeTreeGenerator;

/// Pure-Rust .NET assembly loader & MonoBehaviour TypeTree generator (via `unity-typetree-gen` + `dotnetdll`)
/// plus hardcoded Live2D Cubism fallback schemas matching AssetStudioMod.
pub struct AssemblyLoader {
    assembly_dir: RwLock<Option<PathBuf>>,
    memory_assemblies: RwLock<HashMap<String, Vec<u8>>>,
    memory_label: RwLock<Option<String>>,
    generators: RwLock<HashMap<String, AssemblyTypeTreeGenerator>>,
}

impl Default for AssemblyLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl AssemblyLoader {
    pub fn new() -> Self {
        Self {
            assembly_dir: RwLock::new(None),
            memory_assemblies: RwLock::new(HashMap::new()),
            memory_label: RwLock::new(None),
            generators: RwLock::new(HashMap::new()),
        }
    }

    pub fn set_assembly_dir(&self, dir: Option<PathBuf>) {
        *self.assembly_dir.write() = dir;
        self.memory_assemblies.write().clear();
        *self.memory_label.write() = None;
        self.generators.write().clear();
    }

    /// Loads .NET `.dll` assemblies directly from memory (for WebAssembly / browser folder selection).
    pub fn set_memory_assemblies(&self, label: Option<String>, files: Vec<(String, Vec<u8>)>) {
        *self.assembly_dir.write() = None;
        let mut map = HashMap::with_capacity(files.len());
        for (name, bytes) in files {
            let fname = Path::new(&name)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(name);
            map.insert(fname.to_ascii_lowercase(), bytes);
        }
        let has_files = !map.is_empty();
        *self.memory_assemblies.write() = map;
        *self.memory_label.write() = if has_files { label } else { None };
        self.generators.write().clear();
    }

    pub fn assembly_dir(&self) -> Option<PathBuf> {
        self.assembly_dir
            .read()
            .clone()
            .or_else(|| self.memory_label.read().as_ref().map(PathBuf::from))
    }

    pub fn is_loaded(&self) -> bool {
        self.assembly_dir.read().is_some() || !self.memory_assemblies.read().is_empty()
    }

    /// Generates a complete `TypeTree` for a `MonoBehaviour` using loaded .NET assemblies or Live2D fallbacks.
    pub fn generate_typetree(
        &self,
        manager: &AssetsManager,
        key: ObjectKey,
        mb: &MonoBehaviour,
    ) -> Option<TypeTree> {
        let sf = manager.assets_file_list.get(key.file_index)?;
        let version = &sf.version;

        let script_key = manager.resolve_pptr(key.file_index, mb.script)?;
        let script = match manager.objects.get(&script_key).map(|o| &o.parsed) {
            Some(ParsedObject::MonoScript(ms)) => ms,
            _ => return None,
        };

        // 1. Try in-memory .NET assemblies (WebAssembly / browser folder)
        if !self.memory_assemblies.read().is_empty() {
            if let Some(tt) = self.generate_from_memory_assemblies(version, script) {
                return Some(tt);
            }
        }

        // 2. Try on-disk .NET assembly folder
        if let Some(dir) = self.assembly_dir.read().clone() {
            if let Some(tt) = self.generate_from_assemblies(&dir, version, script) {
                return Some(tt);
            }
        }

        // 3. Fallback: hardcoded Live2D Cubism TypeTrees (AssetStudioMod compatibility!)
        generate_cubism_fallback_typetree(&script.class_name, version)
    }

    fn generate_from_memory_assemblies(
        &self,
        version: &UnityVersion,
        script: &MonoScript,
    ) -> Option<TypeTree> {
        let ver_key = version.full_version.clone();
        let rabex_ver = parse_rabex_version(version);

        let mem = self.memory_assemblies.read();
        let loader = |name: &str| -> std::io::Result<Vec<u8>> {
            let lower = name.to_ascii_lowercase();
            let with_dll = if lower.ends_with(".dll") {
                lower.clone()
            } else {
                format!("{lower}.dll")
            };
            mem.get(&lower)
                .or_else(|| mem.get(&with_dll))
                .cloned()
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("assembly not found: {name}"),
                    )
                })
        };

        let mut gens = self.generators.write();
        let generator = gens
            .entry(ver_key)
            .or_insert_with(|| AssemblyTypeTreeGenerator::new(rabex_ver));

        let mut asm_name = script.assembly_name.clone();
        if !asm_name.is_empty() && !asm_name.ends_with(".dll") {
            asm_name.push_str(".dll");
        }

        let maybe_node = generator
            .generate(&loader, &asm_name, &script.name_space, &script.class_name)
            .ok()
            .flatten()
            .or_else(|| {
                if asm_name.eq_ignore_ascii_case("UnityEngine.dll") {
                    for fname in mem.keys() {
                        if fname.ends_with(".dll") {
                            if let Ok(Some(node)) = generator.generate(
                                &loader,
                                fname,
                                &script.name_space,
                                &script.class_name,
                            ) {
                                return Some(node);
                            }
                        }
                    }
                }
                None
            })?;

        let mut nodes = build_monobehaviour_header_nodes(version);
        for child in &maybe_node.children {
            flatten_rabex_node(child, 1, &mut nodes);
        }
        Some(TypeTree {
            nodes,
            string_buffer: Vec::new(),
        })
    }

    fn generate_from_assemblies(
        &self,
        dir: &Path,
        version: &UnityVersion,
        script: &MonoScript,
    ) -> Option<TypeTree> {
        let ver_key = version.full_version.clone();
        let rabex_ver = parse_rabex_version(version);

        let mut gens = self.generators.write();
        let generator = gens
            .entry(ver_key)
            .or_insert_with(|| AssemblyTypeTreeGenerator::new(rabex_ver));

        let mut asm_name = script.assembly_name.clone();
        if !asm_name.is_empty() && !asm_name.ends_with(".dll") {
            asm_name.push_str(".dll");
        }

        let maybe_node = generator
            .generate_from_dir(dir, &asm_name, &script.name_space, &script.class_name)
            .ok()
            .flatten()
            .or_else(|| {
                // Unity 2017.3+ modular UnityEngine fallback: scan all DLLs in dir
                if asm_name.eq_ignore_ascii_case("UnityEngine.dll") {
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for e in entries.flatten() {
                            let p = e.path();
                            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll")) {
                                if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                                    if let Ok(Some(node)) = generator.generate_from_dir(
                                        dir,
                                        fname,
                                        &script.name_space,
                                        &script.class_name,
                                    ) {
                                        return Some(node);
                                    }
                                }
                            }
                        }
                    }
                }
                None
            })?;

        let mut nodes = build_monobehaviour_header_nodes(version);
        for child in &maybe_node.children {
            flatten_rabex_node(child, 1, &mut nodes);
        }
        Some(TypeTree {
            nodes,
            string_buffer: Vec::new(),
        })
    }
}

fn parse_rabex_version(version: &UnityVersion) -> unity_typetree_gen::UnityVersion {
    version
        .full_version
        .parse::<unity_typetree_gen::UnityVersion>()
        .unwrap_or_else(|_| {
            format!(
                "{}.{}.{}f1",
                version.major.max(5),
                version.minor.max(0),
                version.patch.max(0)
            )
            .parse()
            .unwrap()
        })
}

fn flatten_rabex_node(
    node: &unity_typetree_gen::TypeTreeNode,
    level: i32,
    out: &mut Vec<TypeTreeNode>,
) {
    let idx = out.len() as i32;
    out.push(TypeTreeNode {
        type_name: node.m_Type.clone(),
        name: node.m_Name.clone(),
        byte_size: node.m_ByteSize,
        index: idx,
        type_flags: node.m_TypeFlags as i32,
        version: node.m_Version as i32,
        meta_flag: node.m_MetaFlag.unwrap_or(0),
        level,
        type_str_offset: 0,
        name_str_offset: 0,
        ref_type_hash: 0,
    });
    for child in &node.children {
        flatten_rabex_node(child, level + 1, out);
    }
}

fn make_node(
    type_name: &str,
    name: &str,
    level: i32,
    byte_size: i32,
    align: bool,
    is_array: bool,
) -> TypeTreeNode {
    TypeTreeNode {
        type_name: type_name.to_string(),
        name: name.to_string(),
        byte_size,
        index: 0,
        type_flags: if is_array { TYPE_FLAG_IS_ARRAY } else { 0 },
        version: 1,
        meta_flag: if align { ALIGN_BYTES_FLAG } else { 0 },
        level,
        type_str_offset: 0,
        name_str_offset: 0,
        ref_type_hash: 0,
    }
}

fn push_pptr(nodes: &mut Vec<TypeTreeNode>, pptr_type: &str, name: &str, level: i32, is_v5: bool) {
    nodes.push(make_node(pptr_type, name, level, if is_v5 { 12 } else { 8 }, false, false));
    nodes.push(make_node("int", "m_FileID", level + 1, 4, false, false));
    nodes.push(make_node(
        if is_v5 { "SInt64" } else { "int" },
        "m_PathID",
        level + 1,
        if is_v5 { 8 } else { 4 },
        false,
        false,
    ));
}

fn push_string(nodes: &mut Vec<TypeTreeNode>, name: &str, level: i32) {
    nodes.push(make_node("string", name, level, -1, false, false));
    nodes.push(make_node("Array", "Array", level + 1, -1, true, true));
    nodes.push(make_node("int", "size", level + 2, 4, false, false));
    nodes.push(make_node("char", "data", level + 2, 1, false, false));
}

fn push_primitive_array(nodes: &mut Vec<TypeTreeNode>, elem_type: &str, elem_size: i32, name: &str, level: i32, align: bool) {
    nodes.push(make_node("vector", name, level, -1, false, false));
    nodes.push(make_node("Array", "Array", level + 1, -1, align, true));
    nodes.push(make_node("int", "size", level + 2, 4, false, false));
    nodes.push(make_node(elem_type, "data", level + 2, elem_size, false, false));
}

fn push_string_array(nodes: &mut Vec<TypeTreeNode>, name: &str, level: i32) {
    nodes.push(make_node("vector", name, level, -1, false, false));
    nodes.push(make_node("Array", "Array", level + 1, -1, false, true));
    nodes.push(make_node("int", "size", level + 2, 4, false, false));
    push_string(nodes, "data", level + 2);
}

fn push_pptr_array(nodes: &mut Vec<TypeTreeNode>, pptr_type: &str, name: &str, level: i32, is_v5: bool) {
    nodes.push(make_node("vector", name, level, -1, false, false));
    nodes.push(make_node("Array", "Array", level + 1, -1, false, true));
    nodes.push(make_node("int", "size", level + 2, 4, false, false));
    push_pptr(nodes, pptr_type, "data", level + 2, is_v5);
}

fn build_monobehaviour_header_nodes(version: &UnityVersion) -> Vec<TypeTreeNode> {
    let is_v5 = version.ge_major(5);
    let mut nodes = Vec::new();
    nodes.push(make_node("MonoBehaviour", "Base", 0, -1, false, false));
    push_pptr(&mut nodes, "PPtr<GameObject>", "m_GameObject", 1, is_v5);
    nodes.push(make_node("UInt8", "m_Enabled", 1, 1, true, false));
    push_pptr(&mut nodes, "PPtr<MonoScript>", "m_Script", 1, is_v5);
    push_string(&mut nodes, "m_Name", 1);
    nodes
}

/// Hardcoded fallback TypeTrees for Live2D Cubism MonoBehaviours when Managed DLLs are not loaded.
pub fn generate_cubism_fallback_typetree(
    class_name: &str,
    version: &UnityVersion,
) -> Option<TypeTree> {
    let is_v5 = version.ge_major(5);
    let mut nodes = build_monobehaviour_header_nodes(version);
    match class_name {
        "CubismModel" => {
            push_pptr(&mut nodes, "PPtr<$CubismMoc>", "_moc", 1, is_v5);
        }
        "CubismMoc" => {
            push_primitive_array(&mut nodes, "UInt8", 1, "_bytes", 1, true);
        }
        "CubismFadeController" => {
            push_pptr(&mut nodes, "PPtr<$CubismFadeMotionList>", "CubismFadeMotionList", 1, is_v5);
        }
        "CubismFadeMotionList" => {
            push_primitive_array(&mut nodes, "SInt32", 4, "MotionInstanceIds", 1, false);
            push_pptr_array(&mut nodes, "PPtr<$CubismFadeMotionData>", "CubismFadeMotionObjects", 1, is_v5);
        }
        "CubismExpressionController" => {
            push_pptr(&mut nodes, "PPtr<$CubismExpressionList>", "ExpressionsList", 1, is_v5);
        }
        "CubismExpressionList" => {
            push_pptr_array(&mut nodes, "PPtr<$CubismExpressionData>", "CubismExpressionObjects", 1, is_v5);
        }
        "CubismExpressionData" => {
            push_string(&mut nodes, "Type", 1);
            nodes.push(make_node("float", "FadeInTime", 1, 4, false, false));
            nodes.push(make_node("float", "FadeOutTime", 1, 4, false, false));
            nodes.push(make_node("vector", "Parameters", 1, -1, false, false));
            nodes.push(make_node("Array", "Array", 2, -1, false, true));
            nodes.push(make_node("int", "size", 3, 4, false, false));
            nodes.push(make_node("SerializableExpressionParameter", "data", 3, -1, false, false));
            push_string(&mut nodes, "Id", 4);
            nodes.push(make_node("float", "Value", 4, 4, false, false));
            nodes.push(make_node("SInt32", "Blend", 4, 4, false, false));
        }
        "CubismDisplayInfoParameterName" | "CubismDisplayInfoPartName" => {
            push_string(&mut nodes, "Name", 1);
        }
        "CubismPosePart" => {
            nodes.push(make_node("SInt32", "GroupIndex", 1, 4, false, false));
            nodes.push(make_node("SInt32", "PartIndex", 1, 4, false, false));
            push_string_array(&mut nodes, "Link", 1);
        }
        "CubismRenderer" => {
            push_pptr(&mut nodes, "PPtr<$Texture2D>", "_mainTexture", 1, is_v5);
        }
        _ => return None,
    }
    Some(TypeTree {
        nodes,
        string_buffer: Vec::new(),
    })
}
