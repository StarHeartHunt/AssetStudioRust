use assetstudio_core::classes::Mesh;
use assetstudio_core::{AssetStudioError, Result};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshSubmeshRange {
    pub index_start: u32,
    pub index_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshPreviewData {
    pub name: String,
    /// Right-handed X-mirrored flat XYZ positions (len = vertex_count * 3)
    pub positions: Vec<f32>,
    /// Mesh normals (flat XYZ, len = vertex_count * 3)
    pub normals: Vec<f32>,
    /// Recalculated smooth normals (flat XYZ, len = vertex_count * 3)
    pub smooth_normals: Vec<f32>,
    /// Vertex colors RGBA (len = vertex_count * 4; defaults to 0.5,0.5,0.5,1.0 if mesh has none)
    pub colors: Vec<f32>,
    /// UV0 flat XY (len = vertex_count * 2, empty if none)
    pub uvs: Vec<f32>,
    /// Triangle indices with reversed winding
    pub indices: Vec<u32>,
    pub submeshes: Vec<MeshSubmeshRange>,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub vertex_count: u32,
    pub triangle_count: u32,
    pub has_mesh_normals: bool,
    pub has_vertex_colors: bool,
}

fn sanitize_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// Exports a Unity `Mesh` to Wavefront `.obj` text matching AssetStudio's exact coordinate system & formatting.
pub fn export_mesh_obj(mesh: &mut Mesh) -> Result<String> {
    mesh.process_data()?;
    let vcount = mesh.vertex_count.max(0) as usize;
    if vcount == 0 || mesh.vertices.is_empty() {
        return Err(AssetStudioError::InvalidData("mesh has no vertices".into()));
    }

    let mut sb = String::with_capacity(vcount * 48);
    let _ = writeln!(sb, "g {}", mesh.name);

    // Positions: (-x, y, z)
    let v_comp = (mesh.vertices.len() / vcount).max(3);
    for i in 0..vcount {
        let x = sanitize_f32(-mesh.vertices[i * v_comp]);
        let y = sanitize_f32(mesh.vertices[i * v_comp + 1]);
        let z = sanitize_f32(mesh.vertices[i * v_comp + 2]);
        let _ = writeln!(sb, "v {x} {y} {z}");
    }

    // UV0
    let has_uv = !mesh.uvs[0].is_empty() && mesh.uvs[0].len() >= vcount * 2;
    if has_uv {
        let uv_comp = (mesh.uvs[0].len() / vcount).max(2);
        for i in 0..vcount {
            let u = sanitize_f32(mesh.uvs[0][i * uv_comp]);
            let v = sanitize_f32(mesh.uvs[0][i * uv_comp + 1]);
            let _ = writeln!(sb, "vt {u} {v}");
        }
    }

    // Normals: (-nx, ny, nz)
    let has_norm = !mesh.normals.is_empty() && mesh.normals.len() >= vcount * 3;
    if has_norm {
        let n_comp = (mesh.normals.len() / vcount).max(3);
        for i in 0..vcount {
            let nx = sanitize_f32(-mesh.normals[i * n_comp]);
            let ny = sanitize_f32(mesh.normals[i * n_comp + 1]);
            let nz = sanitize_f32(mesh.normals[i * n_comp + 2]);
            let _ = writeln!(sb, "vn {nx} {ny} {nz}");
        }
    }

    for sm_idx in 0..mesh.sub_meshes.len() {
        let _ = writeln!(sb, "g {}_{sm_idx}", mesh.name);
        let tris = mesh.get_submesh_triangles(sm_idx);
        for tri in tris.chunks_exact(3) {
            let a = tri[2] + 1;
            let b = tri[1] + 1;
            let c = tri[0] + 1;
            match (has_uv, has_norm) {
                (true, true) => {
                    let _ = writeln!(sb, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}");
                }
                (true, false) => {
                    let _ = writeln!(sb, "f {a}/{a} {b}/{b} {c}/{c}");
                }
                (false, true) => {
                    let _ = writeln!(sb, "f {a}//{a} {b}//{b} {c}//{c}");
                }
                (false, false) => {
                    let _ = writeln!(sb, "f {a} {b} {c}");
                }
            }
        }
    }

    Ok(sb)
}

/// Builds 3D preview geometry for the Electron Three.js viewer, including both mesh normals
/// and recalculated smooth normals (matching AssetStudio's `Ctrl+N` mode).
pub fn build_mesh_preview(mesh: &mut Mesh) -> Result<MeshPreviewData> {
    mesh.process_data()?;
    let vcount = mesh.vertex_count.max(0) as usize;
    if vcount == 0 || mesh.vertices.is_empty() {
        return Err(AssetStudioError::InvalidData("mesh has no vertices".into()));
    }

    let v_comp = (mesh.vertices.len() / vcount).max(3);
    let mut positions = Vec::with_capacity(vcount * 3);
    let mut bbox_min = [f32::INFINITY; 3];
    let mut bbox_max = [f32::NEG_INFINITY; 3];

    for i in 0..vcount {
        let x = sanitize_f32(-mesh.vertices[i * v_comp]);
        let y = sanitize_f32(mesh.vertices[i * v_comp + 1]);
        let z = sanitize_f32(mesh.vertices[i * v_comp + 2]);
        positions.extend_from_slice(&[x, y, z]);
        bbox_min[0] = bbox_min[0].min(x);
        bbox_min[1] = bbox_min[1].min(y);
        bbox_min[2] = bbox_min[2].min(z);
        bbox_max[0] = bbox_max[0].max(x);
        bbox_max[1] = bbox_max[1].max(y);
        bbox_max[2] = bbox_max[2].max(z);
    }

    let has_mesh_normals = !mesh.normals.is_empty() && mesh.normals.len() >= vcount * 3;
    let mut normals = Vec::with_capacity(vcount * 3);
    if has_mesh_normals {
        let n_comp = (mesh.normals.len() / vcount).max(3);
        for i in 0..vcount {
            normals.push(sanitize_f32(-mesh.normals[i * n_comp]));
            normals.push(sanitize_f32(mesh.normals[i * n_comp + 1]));
            normals.push(sanitize_f32(mesh.normals[i * n_comp + 2]));
        }
    }

    let has_vertex_colors = !mesh.colors.is_empty() && mesh.colors.len() >= vcount * 3;
    let mut colors = Vec::with_capacity(vcount * 4);
    if has_vertex_colors {
        let c_comp = mesh.colors.len() / vcount;
        for i in 0..vcount {
            colors.push(sanitize_f32(mesh.colors[i * c_comp]));
            colors.push(sanitize_f32(mesh.colors[i * c_comp + 1]));
            colors.push(sanitize_f32(mesh.colors[i * c_comp + 2]));
            colors.push(if c_comp >= 4 {
                sanitize_f32(mesh.colors[i * c_comp + 3])
            } else {
                1.0
            });
        }
    } else {
        for _ in 0..vcount {
            colors.extend_from_slice(&[0.5, 0.5, 0.5, 1.0]);
        }
    }

    let mut uvs = Vec::new();
    if !mesh.uvs[0].is_empty() && mesh.uvs[0].len() >= vcount * 2 {
        let uv_comp = (mesh.uvs[0].len() / vcount).max(2);
        uvs.reserve(vcount * 2);
        for i in 0..vcount {
            uvs.push(sanitize_f32(mesh.uvs[0][i * uv_comp]));
            uvs.push(sanitize_f32(mesh.uvs[0][i * uv_comp + 1]));
        }
    }

    let mut indices = Vec::new();
    let mut submeshes = Vec::new();
    for sm_idx in 0..mesh.sub_meshes.len() {
        let start = indices.len() as u32;
        let tris = mesh.get_submesh_triangles(sm_idx);
        for tri in tris.chunks_exact(3) {
            if (tri[0] as usize) < vcount
                && (tri[1] as usize) < vcount
                && (tri[2] as usize) < vcount
            {
                indices.push(tri[2]);
                indices.push(tri[1]);
                indices.push(tri[0]);
            }
        }
        submeshes.push(MeshSubmeshRange {
            index_start: start,
            index_count: indices.len() as u32 - start,
        });
    }

    // Compute smooth area-weighted normals
    let mut smooth_normals = vec![0.0f32; vcount * 3];
    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let p0 = [positions[i0 * 3], positions[i0 * 3 + 1], positions[i0 * 3 + 2]];
        let p1 = [positions[i1 * 3], positions[i1 * 3 + 1], positions[i1 * 3 + 2]];
        let p2 = [positions[i2 * 3], positions[i2 * 3 + 1], positions[i2 * 3 + 2]];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let nx = e1[1] * e2[2] - e1[2] * e2[1];
        let ny = e1[2] * e2[0] - e1[0] * e2[2];
        let nz = e1[0] * e2[1] - e1[1] * e2[0];
        for idx in [i0, i1, i2] {
            smooth_normals[idx * 3] += nx;
            smooth_normals[idx * 3 + 1] += ny;
            smooth_normals[idx * 3 + 2] += nz;
        }
    }
    for n in smooth_normals.chunks_exact_mut(3) {
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len > 1e-8 {
            n[0] /= len;
            n[1] /= len;
            n[2] /= len;
        } else {
            n[0] = 0.0;
            n[1] = 1.0;
            n[2] = 0.0;
        }
    }

    if !has_mesh_normals {
        normals = smooth_normals.clone();
    }

    Ok(MeshPreviewData {
        name: mesh.name.clone(),
        positions,
        normals,
        smooth_normals,
        colors,
        uvs,
        triangle_count: (indices.len() / 3) as u32,
        indices,
        submeshes,
        bbox_min,
        bbox_max,
        vertex_count: vcount as u32,
        has_mesh_normals,
        has_vertex_colors,
    })
}
