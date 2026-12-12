use crate::texture::decode_texture2d;
use assetstudio_core::classes::{
    ObjectKey, ParsedObject, Sprite, SpritePackingMode, SpritePackingRotation, SpriteSettings,
    Texture2D,
};
use assetstudio_core::math::{Rectf, Vector2};
use assetstudio_core::{AssetStudioError, AssetsManager, Result};
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpriteMaskMode {
    Off,
    On,
    Preview,
    MaskOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpriteInfo {
    pub width: u32,
    pub height: u32,
    pub keep_original_size: bool,
    pub has_alpha_texture: bool,
    pub parent_texture_key: Option<ObjectKey>,
}

struct ResolvedSpriteData<'a> {
    texture: &'a Texture2D,
    texture_key: ObjectKey,
    alpha_texture: Option<&'a Texture2D>,
    texture_rect: Rectf,
    texture_rect_offset: Vector2,
    downscale_multiplier: f32,
    settings: SpriteSettings,
}

fn resolve_sprite_data<'a>(
    manager: &'a AssetsManager,
    sprite_key: ObjectKey,
    sprite: &'a Sprite,
) -> Option<ResolvedSpriteData<'a>> {
    // 1. Check SpriteAtlas (direct PPtr or reverse-bound sprite_to_atlas)
    let atlas_key = manager
        .resolve_pptr(sprite_key.file_index, sprite.sprite_atlas)
        .or_else(|| manager.sprite_to_atlas.get(&sprite_key).copied());

    if let Some(ak) = atlas_key {
        if let Some(ParsedObject::SpriteAtlas(atlas)) = manager.objects.get(&ak).map(|o| &o.parsed)
        {
            if let Some((_, data)) = atlas
                .render_data_map
                .iter()
                .find(|(k, _)| *k == sprite.render_data_key)
            {
                if let Some(tk) = manager.resolve_pptr(ak.file_index, data.texture) {
                    if let Some(ParsedObject::Texture2D(tex)) =
                        manager.objects.get(&tk).map(|o| &o.parsed)
                    {
                        let alpha_tex = manager
                            .resolve_pptr(ak.file_index, data.alpha_texture)
                            .and_then(|k| match manager.objects.get(&k).map(|o| &o.parsed) {
                                Some(ParsedObject::Texture2D(t)) => Some(t),
                                _ => None,
                            });
                        return Some(ResolvedSpriteData {
                            texture: tex,
                            texture_key: tk,
                            alpha_texture: alpha_tex,
                            texture_rect: data.texture_rect,
                            texture_rect_offset: data.texture_rect_offset,
                            downscale_multiplier: data.downscale_multiplier,
                            settings: data.settings,
                        });
                    }
                }
            }
        }
    }

    // 2. Fallback to Sprite.m_RD
    let tk = manager.resolve_pptr(sprite_key.file_index, sprite.rd.texture)?;
    let tex = match manager.objects.get(&tk).map(|o| &o.parsed) {
        Some(ParsedObject::Texture2D(t)) => t,
        _ => return None,
    };
    let alpha_tex = manager
        .resolve_pptr(sprite_key.file_index, sprite.rd.alpha_texture)
        .and_then(|k| match manager.objects.get(&k).map(|o| &o.parsed) {
            Some(ParsedObject::Texture2D(t)) => Some(t),
            _ => None,
        });

    Some(ResolvedSpriteData {
        texture: tex,
        texture_key: tk,
        alpha_texture: alpha_tex,
        texture_rect: sprite.rd.texture_rect,
        texture_rect_offset: sprite.rd.texture_rect_offset,
        downscale_multiplier: sprite.rd.downscale_multiplier,
        settings: sprite.rd.settings,
    })
}

pub fn get_sprite_info(
    manager: &AssetsManager,
    sprite_key: ObjectKey,
    sprite: &Sprite,
    keep_original_size: bool,
) -> Option<SpriteInfo> {
    let resolved = resolve_sprite_data(manager, sprite_key, sprite)?;
    let (w, h) = if keep_original_size {
        (
            sprite.rect.width.round().max(0.0) as u32,
            sprite.rect.height.round().max(0.0) as u32,
        )
    } else {
        (
            resolved.texture_rect.width.round().max(0.0) as u32,
            resolved.texture_rect.height.round().max(0.0) as u32,
        )
    };
    Some(SpriteInfo {
        width: w,
        height: h,
        keep_original_size,
        has_alpha_texture: resolved.alpha_texture.is_some(),
        parent_texture_key: Some(resolved.texture_key),
    })
}

pub fn render_sprite(
    manager: &AssetsManager,
    sprite_key: ObjectKey,
    sprite: &Sprite,
    keep_original_size: bool,
    mask_mode: SpriteMaskMode,
) -> Result<RgbaImage> {
    let resolved = resolve_sprite_data(manager, sprite_key, sprite).ok_or_else(|| {
        AssetStudioError::ResourceNotFound("parent Texture2D for Sprite not found".into())
    })?;

    if sprite.rect.width <= 0.0
        || sprite.rect.height <= 0.0
        || resolved.texture_rect.width <= 0.0
        || resolved.texture_rect.height <= 0.0
    {
        return Err(AssetStudioError::InvalidData(
            "Sprite has zero width or height".into(),
        ));
    }

    if mask_mode == SpriteMaskMode::MaskOnly {
        if let Some(alpha_tex) = resolved.alpha_texture {
            return cut_sprite_from_texture(alpha_tex, sprite, &resolved, keep_original_size);
        }
    }

    let mut img = cut_sprite_from_texture(resolved.texture, sprite, &resolved, keep_original_size)?;

    if matches!(mask_mode, SpriteMaskMode::On | SpriteMaskMode::Preview) {
        if let Some(alpha_tex) = resolved.alpha_texture {
            if let Ok(mut mask_img) =
                cut_sprite_from_texture(alpha_tex, sprite, &resolved, keep_original_size)
            {
                if mask_img.dimensions() != img.dimensions() {
                    let filter = if mask_mode == SpriteMaskMode::Preview {
                        FilterType::Nearest
                    } else {
                        FilterType::CatmullRom
                    };
                    mask_img = imageops::resize(&mask_img, img.width(), img.height(), filter);
                }
                for (px, mpx) in img.pixels_mut().zip(mask_img.pixels()) {
                    px[3] = ((mpx[0] as u16 + mpx[1] as u16 + mpx[2] as u16) / 3) as u8;
                }
            }
        }
    }

    Ok(img)
}

/// Computes content hash matching AssetStudioMod `SpriteConverter.GetSpriteHash`.
pub fn compute_sprite_hash(
    manager: &AssetsManager,
    sprite_key: ObjectKey,
    sprite: &Sprite,
    keep_original_size: bool,
    mask_mode: SpriteMaskMode,
) -> Result<u64> {
    let resolved = resolve_sprite_data(manager, sprite_key, sprite).ok_or_else(|| {
        AssetStudioError::ResourceNotFound("parent Texture2D for Sprite not found".into())
    })?;
    let mut hash = resolved.texture.image_data.hash_xxh3()?;
    if mask_mode != SpriteMaskMode::Off {
        if let Some(alpha_tex) = resolved.alpha_texture {
            if let Ok(ah) = alpha_tex.image_data.hash_xxh3() {
                hash ^= ah;
            }
        }
    }
    let (res_w, res_h) = if keep_original_size {
        (
            sprite.rect.width.round() as i32,
            sprite.rect.height.round() as i32,
        )
    } else {
        (
            resolved.texture_rect.width.round() as i32,
            resolved.texture_rect.height.round() as i32,
        )
    };
    if resolved.texture.width != res_w || resolved.texture.height != res_h {
        let vals: [i32; 10] = [
            resolved.texture_rect.x as i32,
            resolved.texture_rect.y as i32,
            resolved.texture_rect.width as i32,
            resolved.texture_rect.height as i32,
            resolved.texture_rect_offset.x as i32,
            resolved.texture_rect_offset.y as i32,
            sprite.rect.x as i32,
            sprite.rect.y as i32,
            sprite.rect.width as i32,
            sprite.rect.height as i32,
        ];
        let mut bytes = [0u8; 40];
        for (i, v) in vals.iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        hash ^= xxhash_rust::xxh3::xxh3_64(&bytes);
    }
    Ok(hash)
}

/// Draws a 1px solid black outline around `img` for GUI preview (`Ctrl+B`).
pub fn add_preview_border(img: &RgbaImage) -> RgbaImage {
    let w = img.width() + 2;
    let h = img.height() + 2;
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
    imageops::replace(&mut out, img, 1, 1);
    out
}

fn cut_sprite_from_texture(
    tex: &Texture2D,
    sprite: &Sprite,
    resolved: &ResolvedSpriteData<'_>,
    keep_original_size: bool,
) -> Result<RgbaImage> {
    // Decode unflipped (Unity bottom-left origin)
    let mut full = decode_texture2d(tex, false)?;

    let ds = resolved.downscale_multiplier;
    if ds > 0.0 && (ds - 1.0).abs() > 1e-6 {
        let nw = ((tex.width as f32) / ds).round().max(1.0) as u32;
        let nh = ((tex.height as f32) / ds).round().max(1.0) as u32;
        full = imageops::resize(&full, nw, nh, FilterType::Triangle);
    }

    let rect = resolved.texture_rect;
    let rx = (rect.x.max(0.0) as u32).min(full.width());
    let ry = (rect.y.max(0.0) as u32).min(full.height());
    let r_right = ((rect.x + rect.width).ceil().max(0.0) as u32).min(full.width());
    let r_bottom = ((rect.y + rect.height).ceil().max(0.0) as u32).min(full.height());
    let crop_w = r_right.saturating_sub(rx);
    let crop_h = r_bottom.saturating_sub(ry);
    if crop_w == 0 || crop_h == 0 {
        return Err(AssetStudioError::InvalidData(
            "Sprite crop rect outside texture bounds".into(),
        ));
    }

    let mut cropped = imageops::crop_imm(&full, rx, ry, crop_w, crop_h).to_image();

    // Undo packing rotation/flip
    if resolved.settings.packed() {
        cropped = match resolved.settings.packing_rotation() {
            SpritePackingRotation::FlipHorizontal => imageops::flip_horizontal(&cropped),
            SpritePackingRotation::FlipVertical => imageops::flip_vertical(&cropped),
            SpritePackingRotation::Rotate180 => imageops::rotate180(&cropped),
            SpritePackingRotation::Rotate90 => imageops::rotate270(&cropped),
            SpritePackingRotation::None => cropped,
        };
    }

    // Tight mesh clipping (exact polygon rasterization mask)
    if resolved.settings.packing_mode() == SpritePackingMode::Tight {
        let tris = extract_sprite_triangles(sprite);
        if !tris.is_empty() {
            apply_tight_triangle_mask(
                &mut cropped,
                &tris,
                sprite.pixels_to_units,
                sprite.rect.width * sprite.pivot.x - resolved.texture_rect_offset.x,
                sprite.rect.height * sprite.pivot.y - resolved.texture_rect_offset.y,
            );
        }
    }

    // Vertical flip to top-left image space
    let flipped = imageops::flip_vertical(&cropped);

    if keep_original_size {
        let res_w = sprite.rect.width.round().max(1.0) as u32;
        let res_h = sprite.rect.height.round().max(1.0) as u32;
        let mut canvas = RgbaImage::from_pixel(res_w, res_h, Rgba([0, 0, 0, 0]));
        let paste_x = resolved.texture_rect_offset.x as i64;
        let paste_y =
            (res_h as i64) - (resolved.texture_rect_offset.y as i64) - (flipped.height() as i64);
        imageops::overlay(&mut canvas, &flipped, paste_x, paste_y);
        Ok(canvas)
    } else {
        Ok(flipped)
    }
}

fn extract_sprite_triangles(sprite: &Sprite) -> Vec<[Vector2; 3]> {
    let rd = &sprite.rd;
    let mut tris = Vec::new();
    if let Some(vd) = &rd.vertex_data {
        // Unity 5.6+
        let Some(pos_ch) = vd.channels.first() else {
            return tris;
        };
        let Some(stream) = vd.streams.get(pos_ch.stream as usize) else {
            return tris;
        };
        let stride = stream.stride as usize;
        if stride < 12 {
            return tris;
        }
        for sm in &rd.sub_meshes {
            let v_start = sm.first_vertex as usize;
            let v_cnt = sm.vertex_count as usize;
            let mut verts = Vec::with_capacity(v_cnt);
            for i in 0..v_cnt {
                let off = stream.offset as usize
                    + (v_start + i) * stride
                    + pos_ch.offset as usize;
                if off + 8 <= vd.data_size.len() {
                    let x = f32::from_le_bytes(vd.data_size[off..off + 4].try_into().unwrap());
                    let y = f32::from_le_bytes(vd.data_size[off + 4..off + 8].try_into().unwrap());
                    verts.push(Vector2::new(x, y));
                }
            }
            let first_b = sm.first_byte as usize;
            let tri_cnt = (sm.index_count as usize) / 3;
            for t in 0..tri_cnt {
                let b = first_b + t * 6;
                if b + 6 > rd.index_buffer.len() {
                    break;
                }
                let i0 = u16::from_le_bytes([rd.index_buffer[b], rd.index_buffer[b + 1]]) as usize;
                let i1 =
                    u16::from_le_bytes([rd.index_buffer[b + 2], rd.index_buffer[b + 3]]) as usize;
                let i2 =
                    u16::from_le_bytes([rd.index_buffer[b + 4], rd.index_buffer[b + 5]]) as usize;
                let (j0, j1, j2) = (
                    i0.saturating_sub(v_start),
                    i1.saturating_sub(v_start),
                    i2.saturating_sub(v_start),
                );
                if j0 < verts.len() && j1 < verts.len() && j2 < verts.len() {
                    tris.push([verts[j0], verts[j1], verts[j2]]);
                }
            }
        }
    } else if !rd.vertices.is_empty() && rd.indices.len() >= 3 {
        // Unity < 5.6
        for tri in rd.indices.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 < rd.vertices.len() && i1 < rd.vertices.len() && i2 < rd.vertices.len() {
                tris.push([
                    Vector2::new(rd.vertices[i0].pos.x, rd.vertices[i0].pos.y),
                    Vector2::new(rd.vertices[i1].pos.x, rd.vertices[i1].pos.y),
                    Vector2::new(rd.vertices[i2].pos.x, rd.vertices[i2].pos.y),
                ]);
            }
        }
    }
    tris
}

/// Rasterizes all tight-mesh triangles into a boolean coverage bitmap and clears pixels outside the mesh.
fn apply_tight_triangle_mask(
    img: &mut RgbaImage,
    tris: &[[Vector2; 3]],
    scale: f32,
    tx: f32,
    ty: f32,
) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let mut mask = vec![false; w * h];

    let xform = |p: Vector2| -> (f32, f32) { (p.x * scale + tx, p.y * scale + ty) };
    let edge = |ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32| -> f32 {
        (px - ax) * (by - ay) - (py - ay) * (bx - ax)
    };

    for tri in tris {
        let (x0, y0) = xform(tri[0]);
        let (x1, y1) = xform(tri[1]);
        let (x2, y2) = xform(tri[2]);
        let min_x = x0.min(x1).min(x2).floor().max(0.0) as usize;
        let max_x = x0.max(x1).max(x2).ceil().clamp(0.0, (w - 1) as f32) as usize;
        let min_y = y0.min(y1).min(y2).floor().max(0.0) as usize;
        let max_y = y0.max(y1).max(y2).ceil().clamp(0.0, (h - 1) as f32) as usize;
        let area = edge(x0, y0, x1, y1, x2, y2);
        if area.abs() < 1e-6 {
            continue;
        }
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = edge(x1, y1, x2, y2, px, py);
                let w1 = edge(x2, y2, x0, y0, px, py);
                let w2 = edge(x0, y0, x1, y1, px, py);
                let inside = if area > 0.0 {
                    w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4
                } else {
                    w0 <= 1e-4 && w1 <= 1e-4 && w2 <= 1e-4
                };
                if inside {
                    mask[y * w + x] = true;
                }
            }
        }
    }

    for y in 0..h {
        for x in 0..w {
            if !mask[y * w + x] {
                img.put_pixel(x as u32, y as u32, Rgba([0, 0, 0, 0]));
            }
        }
    }
}
