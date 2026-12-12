use crate::error::{AssetStudioError, Result};
use crate::io::EndianReader;
use crate::typetree::{ALIGN_BYTES_FLAG, TypeTree, TypeTreeNode};
use crate::unity_version::UnityVersion;
use base64::Engine;
use serde_json::{Map, Number, Value};
use std::fmt::Write;

/// Returns the contiguous slice representing `nodes[index]` and all its descendants (`level > nodes[index].level`).
pub fn get_subtree(nodes: &[TypeTreeNode], index: usize) -> &[TypeTreeNode] {
    let Some(node) = nodes.get(index) else {
        return &[];
    };
    let level = node.level;
    let mut end = index + 1;
    while end < nodes.len() && nodes[end].level > level {
        end += 1;
    }
    &nodes[index..end]
}

fn validate_tree(nodes: &[TypeTreeNode]) -> Result<()> {
    if nodes.iter().any(|n| n.is_shared_subtree() || n.level > 128) {
        return Err(AssetStudioError::InvalidData(
            "unresolved or excessively deep TypeTree".into(),
        ));
    }
    Ok(())
}

fn has_array_child(nodes: &[TypeTreeNode], index: usize) -> bool {
    nodes
        .get(index + 1)
        .is_some_and(|child| child.level > nodes[index].level && child.type_name == "Array")
}

fn map_fields(nodes: &[TypeTreeNode]) -> Result<(&[TypeTreeNode], &[TypeTreeNode])> {
    // map -> Array -> size, pair -> first, second
    let first = get_subtree(nodes, 4);
    let second = get_subtree(nodes, 4 + first.len());
    if first.is_empty() || second.is_empty() {
        return Err(AssetStudioError::InvalidData(
            "missing TypeTree map field".into(),
        ));
    }
    Ok((first, second))
}

fn read_char(reader: &mut EndianReader, node: &TypeTreeNode) -> Result<char> {
    let code = if node.byte_size == 1 {
        u32::from(reader.read_u8()?)
    } else {
        u32::from(reader.read_u16()?)
    };
    Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
}

/// Dumps an object's bytes using its TypeTree to AssetStudio's exact tab-indented text format.
pub fn read_type_string(
    tree: &TypeTree,
    reader: &mut EndianReader,
    version: &UnityVersion,
) -> Result<String> {
    let mut sb = String::new();
    let nodes = &tree.nodes;
    validate_tree(nodes)?;
    let need_str_align = version.ge_tuple2(2, 1);
    let mut i = 0;
    while i < nodes.len() {
        if read_string_value(&mut sb, nodes, reader, &mut i, need_str_align).is_err() {
            // Partial dump still preserved on read errors (matches AssetStudioMod behavior)
            break;
        }
        i += 1;
    }
    Ok(sb)
}

fn push_indent(sb: &mut String, level: i32) {
    for _ in 0..level.max(0) {
        sb.push('\t');
    }
}

fn read_string_value(
    sb: &mut String,
    nodes: &[TypeTreeNode],
    reader: &mut EndianReader,
    i: &mut usize,
    need_str_align: bool,
) -> Result<()> {
    let node = nodes
        .get(*i)
        .ok_or_else(|| AssetStudioError::InvalidData("missing TypeTree array element".into()))?;
    let level = node.level;
    let var_type = node.type_name.as_str();
    let var_name = node.name.as_str();
    let mut align = (node.meta_flag & ALIGN_BYTES_FLAG) != 0;
    let mut append = true;
    let mut value_str = String::new();

    match var_type {
        "SInt8" => {
            value_str = reader.read_i8()?.to_string();
        }
        "UInt8" => {
            value_str = reader.read_u8()?.to_string();
        }
        "char" => {
            let ch = read_char(reader, node)?;
            value_str = ch.to_string();
        }
        "short" | "SInt16" => {
            value_str = reader.read_i16()?.to_string();
        }
        "UInt16" | "unsigned short" => {
            value_str = reader.read_u16()?.to_string();
        }
        "int" | "SInt32" => {
            value_str = reader.read_i32()?.to_string();
        }
        "UInt32" | "unsigned int" | "Type*" => {
            value_str = reader.read_u32()?.to_string();
        }
        "long long" | "SInt64" => {
            value_str = reader.read_i64()?.to_string();
        }
        "UInt64" | "unsigned long long" | "FileSize" => {
            value_str = reader.read_u64()?.to_string();
        }
        "float" => {
            value_str = format!("{}", reader.read_f32()?);
        }
        "double" => {
            value_str = format!("{}", reader.read_f64()?);
        }
        "bool" => {
            value_str = if reader.read_bool()? { "true" } else { "false" }.to_string();
        }
        "string" if has_array_child(nodes, *i) => {
            append = false;
            let s = reader.read_aligned_string(need_str_align)?;
            push_indent(sb, level);
            let _ = write!(sb, "{var_type} {var_name} = \"{s}\"\r\n");
            let sub = get_subtree(nodes, *i);
            *i += sub.len() - 1;
        }
        "map" => {
            append = false;
            if *i + 1 < nodes.len() && (nodes[*i + 1].meta_flag & ALIGN_BYTES_FLAG) != 0 {
                align = true;
            }
            let map_nodes = get_subtree(nodes, *i);
            *i += map_nodes.len() - 1;
            let (first, second) = map_fields(map_nodes)?;
            let size = reader.read_checked_count(1)?;
            push_indent(sb, level);
            let _ = write!(sb, "{var_type} {var_name}\r\n");
            push_indent(sb, level + 1);
            sb.push_str("Array Array\r\n");
            push_indent(sb, level + 1);
            let _ = write!(sb, "int size = {size}\r\n");
            for j in 0..size {
                push_indent(sb, level + 2);
                let _ = write!(sb, "[{j}]\r\n");
                push_indent(sb, level + 2);
                sb.push_str("pair data\r\n");
                let mut f_idx = 0;
                read_string_value(sb, first, reader, &mut f_idx, need_str_align)?;
                let mut s_idx = 0;
                read_string_value(sb, second, reader, &mut s_idx, need_str_align)?;
            }
        }
        "TypelessData" => {
            append = false;
            let size = reader.read_checked_count(1)?;
            if size > 0 {
                reader.skip(size as u64)?;
            }
            *i += get_subtree(nodes, *i).len() - 1;
            push_indent(sb, level);
            let _ = write!(sb, "{var_type} {var_name}\r\n");
            push_indent(sb, level + 1);
            let _ = write!(sb, "int size = {size}\r\n");
        }
        _ => {
            if has_array_child(nodes, *i) {
                append = false;
                if (nodes[*i + 1].meta_flag & ALIGN_BYTES_FLAG) != 0 {
                    align = true;
                }
                let arr_nodes = get_subtree(nodes, *i);
                *i += arr_nodes.len() - 1;
                let size = reader.read_checked_count(1)?;
                push_indent(sb, level);
                let _ = write!(sb, "{var_type} {var_name}\r\n");
                push_indent(sb, level + 1);
                sb.push_str("Array Array\r\n");
                push_indent(sb, level + 1);
                let _ = write!(sb, "int size = {size}\r\n");

                let elem_type = arr_nodes.get(3).map(|n| n.type_name.as_str()).unwrap_or("");
                let is_font_data_char =
                    var_name.eq_ignore_ascii_case("m_fontdata") && elem_type == "char";
                if size > 8192 && (elem_type == "UInt8" || is_font_data_char) {
                    let bytes = reader.read_bytes(size)?;
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    push_indent(sb, level + 2);
                    let _ = write!(sb, "byte[] data = \"{b64}\"\r\n");
                } else if is_font_data_char {
                    for j in 0..size {
                        let b = reader.read_u8()?;
                        push_indent(sb, level + 2);
                        let _ = write!(sb, "[{j}]\r\n");
                        push_indent(sb, level + 3);
                        let _ = write!(sb, "UInt8 data = {b}\r\n");
                    }
                } else {
                    for j in 0..size {
                        push_indent(sb, level + 2);
                        let _ = write!(sb, "[{j}]\r\n");
                        let mut elem_idx = 3;
                        read_string_value(sb, arr_nodes, reader, &mut elem_idx, need_str_align)?;
                    }
                }
            } else {
                append = false;
                let cls_nodes = get_subtree(nodes, *i);
                *i += cls_nodes.len() - 1;
                push_indent(sb, level);
                let _ = write!(sb, "{var_type} {var_name}\r\n");
                let mut j = 1;
                while j < cls_nodes.len() {
                    read_string_value(sb, cls_nodes, reader, &mut j, need_str_align)?;
                    j += 1;
                }
            }
        }
    }

    if append {
        push_indent(sb, level);
        let _ = write!(sb, "{var_type} {var_name} = {value_str}\r\n");
    }

    if align {
        reader.align4();
    }
    Ok(())
}

/// Deserializes an object using its TypeTree into an order-preserving JSON `Value::Object`.
/// Matches AssetStudioMod's `TypeTreeHelper.ReadType` (including zero-copy `TypelessData` `{Offset, Size}`).
pub fn read_type_value(
    tree: &TypeTree,
    reader: &mut EndianReader,
    version: &UnityVersion,
) -> Result<Value> {
    let nodes = &tree.nodes;
    validate_tree(nodes)?;
    let need_str_align = version.ge_tuple2(2, 1);
    let mut obj = Map::new();
    let mut i = 1; // skips root "Base" node
    while i < nodes.len() {
        let name = nodes[i].name.clone();
        let value = read_json_value(nodes, reader, &mut i, need_str_align)?;
        obj.insert(name, value);
        i += 1;
    }
    Ok(Value::Object(obj))
}

fn f64_to_json(v: f64) -> Value {
    if v.is_finite() {
        Number::from_f64(v)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    } else if v.is_nan() {
        Value::String("NaN".to_string())
    } else if v.is_sign_positive() {
        Value::String("Infinity".to_string())
    } else {
        Value::String("-Infinity".to_string())
    }
}

fn read_json_value(
    nodes: &[TypeTreeNode],
    reader: &mut EndianReader,
    i: &mut usize,
    need_str_align: bool,
) -> Result<Value> {
    let node = nodes
        .get(*i)
        .ok_or_else(|| AssetStudioError::InvalidData("missing TypeTree array element".into()))?;
    let var_type = node.type_name.as_str();
    let var_name = node.name.as_str();
    let mut align = (node.meta_flag & ALIGN_BYTES_FLAG) != 0;

    let value = match var_type {
        "SInt8" => Value::from(reader.read_i8()?),
        "UInt8" => Value::from(reader.read_u8()?),
        "char" => {
            let ch = read_char(reader, node)?;
            Value::String(ch.to_string())
        }
        "short" | "SInt16" => Value::from(reader.read_i16()?),
        "UInt16" | "unsigned short" => Value::from(reader.read_u16()?),
        "int" | "SInt32" => Value::from(reader.read_i32()?),
        "UInt32" | "unsigned int" | "Type*" => Value::from(reader.read_u32()?),
        "long long" | "SInt64" => Value::from(reader.read_i64()?),
        "UInt64" | "unsigned long long" | "FileSize" => Value::from(reader.read_u64()?),
        "float" => f64_to_json(reader.read_f32()? as f64),
        "double" => f64_to_json(reader.read_f64()?),
        "bool" => Value::Bool(reader.read_bool()?),
        "string" if has_array_child(nodes, *i) => {
            let s = reader.read_aligned_string(need_str_align)?;
            let sub = get_subtree(nodes, *i);
            *i += sub.len() - 1;
            Value::String(s)
        }
        "map" => {
            if *i + 1 < nodes.len() && (nodes[*i + 1].meta_flag & ALIGN_BYTES_FLAG) != 0 {
                align = true;
            }
            let map_nodes = get_subtree(nodes, *i);
            *i += map_nodes.len() - 1;
            let (first, second) = map_fields(map_nodes)?;
            let size = reader.read_checked_count(1)?;
            let mut items = Vec::with_capacity(size.min(4096));
            for _ in 0..size {
                let mut f_idx = 0;
                let k = read_json_value(first, reader, &mut f_idx, need_str_align)?;
                let mut s_idx = 0;
                let v = read_json_value(second, reader, &mut s_idx, need_str_align)?;
                let mut pair = Map::new();
                pair.insert("Key".to_string(), k);
                pair.insert("Value".to_string(), v);
                items.push(Value::Object(pair));
            }
            Value::Array(items)
        }
        "TypelessData" => {
            let size = reader.read_checked_count(1)?;
            let offset = if size > 0 {
                let pos = reader.position();
                reader.skip(size as u64)?;
                pos
            } else {
                0
            };
            *i += get_subtree(nodes, *i).len() - 1;
            let mut map = Map::new();
            map.insert("Offset".to_string(), Value::from(offset));
            map.insert("Size".to_string(), Value::from(size));
            Value::Object(map)
        }
        _ => {
            if has_array_child(nodes, *i) {
                if (nodes[*i + 1].meta_flag & ALIGN_BYTES_FLAG) != 0 {
                    align = true;
                }
                let arr_nodes = get_subtree(nodes, *i);
                *i += arr_nodes.len() - 1;
                let size = reader.read_checked_count(1)?;
                let elem_type = arr_nodes.get(3).map(|n| n.type_name.as_str()).unwrap_or("");
                let is_font_data_char =
                    var_name.eq_ignore_ascii_case("m_fontdata") && elem_type == "char";

                if elem_type == "UInt8" || is_font_data_char {
                    let bytes = reader.read_bytes(size)?;
                    if bytes.len() > 8192 {
                        Value::String(base64::engine::general_purpose::STANDARD.encode(&bytes))
                    } else {
                        Value::Array(bytes.into_iter().map(Value::from).collect())
                    }
                } else {
                    let mut arr = Vec::with_capacity(size.min(4096));
                    for _ in 0..size {
                        let mut elem_idx = 3;
                        arr.push(read_json_value(
                            arr_nodes,
                            reader,
                            &mut elem_idx,
                            need_str_align,
                        )?);
                    }
                    Value::Array(arr)
                }
            } else {
                let cls_nodes = get_subtree(nodes, *i);
                *i += cls_nodes.len() - 1;
                let mut obj = Map::new();
                let mut j = 1;
                while j < cls_nodes.len() {
                    let child_name = cls_nodes[j].name.clone();
                    let child_val = read_json_value(cls_nodes, reader, &mut j, need_str_align)?;
                    obj.insert(child_name, child_val);
                    j += 1;
                }
                Value::Object(obj)
            }
        }
    };

    if align {
        reader.align4();
    }
    Ok(value)
}
