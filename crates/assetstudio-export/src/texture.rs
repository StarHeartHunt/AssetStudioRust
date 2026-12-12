use assetstudio_core::classes::{Texture2D, TextureFormat};
use assetstudio_core::io::EndianType;
use assetstudio_core::{AssetStudioError, BuildTarget, Result};
use half::f16;
use image::{ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageFormat {
    Bmp,
    Png,
    Jpeg,
    Tga,
    Webp,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Bmp => ".bmp",
            Self::Png => ".png",
            Self::Jpeg => ".jpg",
            Self::Tga => ".tga",
            Self::Webp => ".webp",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "bmp" => Self::Bmp,
            "jpg" | "jpeg" => Self::Jpeg,
            "tga" => Self::Tga,
            "webp" => Self::Webp,
            _ => Self::Png,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextureInfo {
    pub width: i32,
    pub height: i32,
    pub format: String,
    pub filter_mode: String,
    pub aniso: i32,
    pub mip_bias: f32,
    pub wrap_mode: String,
    pub switch_swizzled: bool,
    pub lightmap_format: i32,
}

impl TextureInfo {
    pub fn from_texture(tex: &Texture2D) -> Self {
        let filter_mode = match tex.texture_settings.filter_mode {
            0 => "Point",
            1 => "Bilinear",
            2 => "Trilinear",
            _ => "Unknown",
        }
        .to_string();
        let wrap_mode = match tex.texture_settings.wrap_mode {
            0 => "Repeat",
            1 => "Clamp",
            2 => "Mirror",
            3 => "MirrorOnce",
            _ => "Unknown",
        }
        .to_string();
        Self {
            width: tex.width,
            height: tex.height,
            format: format!("{:?}", tex.texture_format),
            filter_mode,
            aniso: tex.texture_settings.aniso,
            mip_bias: tex.texture_settings.mip_bias,
            wrap_mode,
            switch_swizzled: is_switch_swizzled(tex),
            lightmap_format: tex.lightmap_format,
        }
    }
}

pub fn is_switch_swizzled(tex: &Texture2D) -> bool {
    tex.platform == BuildTarget::Switch && tex.platform_blob.len() >= 12
}

/// Decodes a Unity `Texture2D` into an `RgbaImage` (`[R, G, B, A]`).
/// Handles Switch deswizzling, Xbox360/BE byte swapping, all Unity & Tuanjie formats,
/// DXT5nm normal map unpacking (`m_LightmapFormat == 3`), and vertical flip (skipped for DXT3).
pub fn decode_texture2d(tex: &Texture2D, flip: bool) -> Result<RgbaImage> {
    let w = tex.width;
    let h = tex.height;
    if w <= 0 || w > 16384 || h <= 0 || h > 16384 {
        return Err(AssetStudioError::InvalidData(format!(
            "invalid texture dimensions {w}x{h}"
        )));
    }
    let width = w as usize;
    let height = h as usize;
    let mut raw = tex.image_data.get_data()?;
    if raw.is_empty() {
        return Err(AssetStudioError::InvalidData(
            "empty texture image data".into(),
        ));
    }

    let mut format = tex.texture_format;
    if is_switch_swizzled(tex) {
        if format == TextureFormat::RGB24 {
            format = TextureFormat::RGBA32;
        } else if format == TextureFormat::BGR24 {
            format = TextureFormat::BGRA32;
        }
        raw = switch_deswizzle(&raw, width, height, format, &tex.platform_blob)?;
    }

    if let Some((side, bytes)) = storage_block(format) {
        let required = width.div_ceil(side) * height.div_ceil(side) * bytes;
        if raw.len() < required {
            return Err(AssetStudioError::UnexpectedEof(format!(
                "{format:?} mip needs {required} bytes, got {}",
                raw.len()
            )));
        }
    }

    let force_be_swap = tex.image_data.endian == EndianType::BigEndian;
    let is_xbox360 = tex.platform == BuildTarget::XBOX360;

    // Decode into RGBA8 buffer `[R, G, B, A]`
    let mut rgba = decode_format_to_rgba(
        &mut raw,
        width,
        height,
        format,
        &tex.version,
        is_xbox360,
        force_be_swap,
    )?;

    // Unpack DXT5nm / normal map when m_LightmapFormat == 3
    if tex.lightmap_format == 3 {
        unpack_normal_rgba(&mut rgba);
    }

    // Vertical flip (AssetStudio explicitly skips flip for DXT3)
    if flip && format != TextureFormat::DXT3 {
        flip_vertical_rgba(&mut rgba, width, height);
    }

    RgbaImage::from_raw(width as u32, height as u32, rgba)
        .ok_or_else(|| AssetStudioError::InvalidData("failed to construct RgbaImage".into()))
}

pub fn encode_image(img: &RgbaImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    match format {
        ImageFormat::Png => {
            let encoder = image::codecs::png::PngEncoder::new(&mut buf);
            encoder
                .write_image(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| AssetStudioError::InvalidData(format!("PNG encode error: {e}")))?;
        }
        ImageFormat::Jpeg => {
            let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90);
            encoder
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| AssetStudioError::InvalidData(format!("JPEG encode error: {e}")))?;
        }
        ImageFormat::Bmp => {
            let encoder = image::codecs::bmp::BmpEncoder::new(&mut buf);
            encoder
                .write_image(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| AssetStudioError::InvalidData(format!("BMP encode error: {e}")))?;
        }
        ImageFormat::Tga => {
            let encoder = image::codecs::tga::TgaEncoder::new(&mut buf);
            encoder
                .write_image(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| AssetStudioError::InvalidData(format!("TGA encode error: {e}")))?;
        }
        ImageFormat::Webp => {
            let mut cur = Cursor::new(&mut buf);
            let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut cur);
            encoder
                .write_image(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|e| AssetStudioError::InvalidData(format!("WebP encode error: {e}")))?;
        }
    }
    Ok(buf)
}

/// Applies AssetStudio's exact R/G/B/A preview channel mask in-place.
pub fn apply_channel_mask(img: &mut RgbaImage, r: bool, g: bool, b: bool, a: bool) {
    let valid_count = [r, g, b, a].into_iter().filter(|&x| x).count();
    let alpha_only = valid_count == 1 && a;
    for px in img.pixels_mut() {
        if alpha_only {
            px[0] = 255;
            px[1] = 255;
            px[2] = 255;
        } else {
            if !r {
                px[0] = 0;
            }
            if !g {
                px[1] = 0;
            }
            if !b {
                px[2] = 0;
            }
            if !a {
                px[3] = 255;
            }
        }
    }
}

fn swap_u16_pairs(buf: &mut [u8]) {
    for chunk in buf.chunks_exact_mut(2) {
        chunk.swap(0, 1);
    }
}

#[inline]
fn downscale_16_to_8(c: u16) -> u8 {
    (((c as u32) * 255 + 32895) >> 16) as u8
}

#[inline]
fn f32_to_u8_round(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

fn bgra_u32_to_rgba_bytes(pixels: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        let b = (p & 0xFF) as u8;
        let g = ((p >> 8) & 0xFF) as u8;
        let r = ((p >> 16) & 0xFF) as u8;
        let a = ((p >> 24) & 0xFF) as u8;
        out.extend_from_slice(&[r, g, b, a]);
    }
    out
}

fn decode_t2d_u32<F>(width: usize, height: usize, f: F) -> Result<Vec<u8>>
where
    F: FnOnce(&mut [u32]) -> std::result::Result<(), &'static str>,
{
    let mut buf = vec![0u32; width * height];
    f(&mut buf)
        .map_err(|e| AssetStudioError::InvalidData(format!("texture2ddecoder error: {e}")))?;
    Ok(bgra_u32_to_rgba_bytes(&buf))
}

fn decode_crunch_format(
    raw: &[u8],
    width: usize,
    height: usize,
    format: TextureFormat,
    version: &assetstudio_core::UnityVersion,
) -> Result<Vec<u8>> {
    let use_unity_crunch = version.ge_tuple2(2017, 3)
        || matches!(
            format,
            TextureFormat::ETC_RGB4Crunched | TextureFormat::ETC2_RGBA8Crunched
        );
    decode_t2d_u32(width, height, |dst| {
        if use_unity_crunch {
            texture2ddecoder::decode_unity_crunch(raw, width, height, dst)
        } else {
            texture2ddecoder::decode_crunch(raw, width, height, dst)
        }
    })
}

// DXT3/5 always use four colors. texture2ddecoder 0.1.2 decodes their
// color block as BC1, which would select the three-color palette for c0 <= c1.
// Exchanging endpoints exchanges selectors 0/1 and 2/3, leaving alpha intact.
fn normalize_dxt_colors(raw: &mut [u8]) {
    for block in raw.chunks_exact_mut(16) {
        let c0 = u16::from_le_bytes([block[8], block[9]]);
        let c1 = u16::from_le_bytes([block[10], block[11]]);
        if c0 < c1 {
            block[8..12].rotate_left(2);
            for selectors in &mut block[12..] {
                *selectors ^= 0x55;
            }
        } else if c0 == c1 {
            block[12..].fill(0);
        }
    }
}

fn decode_format_to_rgba(
    raw: &mut [u8],
    width: usize,
    height: usize,
    format: TextureFormat,
    version: &assetstudio_core::UnityVersion,
    is_xbox360: bool,
    force_be_swap: bool,
) -> Result<Vec<u8>> {
    let px_count = width * height;
    let mut out = vec![0u8; px_count * 4];

    match format {
        TextureFormat::Alpha8 => {
            for i in 0..px_count.min(raw.len()) {
                out[i * 4] = 255;
                out[i * 4 + 1] = 255;
                out[i * 4 + 2] = 255;
                out[i * 4 + 3] = raw[i];
            }
            Ok(out)
        }
        TextureFormat::ARGB4444 => {
            if is_xbox360 || force_be_swap {
                swap_u16_pairs(raw);
            }
            for i in 0..px_count.min(raw.len() / 2) {
                let p = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
                let b = (p & 0xF) as u8;
                let g = ((p >> 4) & 0xF) as u8;
                let r = ((p >> 8) & 0xF) as u8;
                let a = ((p >> 12) & 0xF) as u8;
                out[i * 4] = (r << 4) | r;
                out[i * 4 + 1] = (g << 4) | g;
                out[i * 4 + 2] = (b << 4) | b;
                out[i * 4 + 3] = (a << 4) | a;
            }
            Ok(out)
        }
        TextureFormat::RGB24 => {
            for i in 0..px_count.min(raw.len() / 3) {
                out[i * 4] = raw[i * 3];
                out[i * 4 + 1] = raw[i * 3 + 1];
                out[i * 4 + 2] = raw[i * 3 + 2];
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::BGR24 => {
            for i in 0..px_count.min(raw.len() / 3) {
                out[i * 4] = raw[i * 3 + 2];
                out[i * 4 + 1] = raw[i * 3 + 1];
                out[i * 4 + 2] = raw[i * 3];
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGBA32 => {
            let n = (px_count * 4).min(raw.len());
            out[..n].copy_from_slice(&raw[..n]);
            Ok(out)
        }
        TextureFormat::ARGB32 => {
            for i in 0..px_count.min(raw.len() / 4) {
                out[i * 4] = raw[i * 4 + 1];
                out[i * 4 + 1] = raw[i * 4 + 2];
                out[i * 4 + 2] = raw[i * 4 + 3];
                out[i * 4 + 3] = raw[i * 4];
            }
            Ok(out)
        }
        TextureFormat::BGRA32 => {
            for i in 0..px_count.min(raw.len() / 4) {
                out[i * 4] = raw[i * 4 + 2];
                out[i * 4 + 1] = raw[i * 4 + 1];
                out[i * 4 + 2] = raw[i * 4];
                out[i * 4 + 3] = raw[i * 4 + 3];
            }
            Ok(out)
        }
        TextureFormat::RGB565 => {
            if is_xbox360 || force_be_swap {
                swap_u16_pairs(raw);
            }
            for i in 0..px_count.min(raw.len() / 2) {
                let p = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
                let b = (((p << 3) & 0xF8) | ((p >> 2) & 7)) as u8;
                let g = (((p >> 3) & 0xFC) | ((p >> 9) & 3)) as u8;
                let r = (((p >> 8) & 0xF8) | ((p >> 13) & 7)) as u8;
                out[i * 4] = r;
                out[i * 4 + 1] = g;
                out[i * 4 + 2] = b;
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::R16 => {
            for i in 0..px_count.min(raw.len() / 2) {
                let v = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
                out[i * 4] = downscale_16_to_8(v);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::DXT1 => {
            if is_xbox360 {
                swap_u16_pairs(raw);
            }
            decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_bc1(raw, width, height, dst)
            })
        }
        TextureFormat::DXT3 => {
            normalize_dxt_colors(raw);
            let mut decoded = decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_bc3(raw, width, height, dst)
            })?;
            // Overwrite 4-bit explicit alpha per 4x4 block (matching AssetStudioMod)
            let bx_count = width.div_ceil(4);
            let by_count = height.div_ceil(4);
            let mut offset = 0usize;
            for by in 0..by_count {
                for bx in 0..bx_count {
                    if offset + 8 > raw.len() {
                        break;
                    }
                    let alpha_packed =
                        u64::from_le_bytes(raw[offset..offset + 8].try_into().unwrap());
                    for py in 0..4 {
                        for px in 0..4 {
                            let x = bx * 4 + px;
                            let y = by * 4 + py;
                            if x < width && y < height {
                                let idx = py * 4 + px;
                                let a = (((alpha_packed >> (idx * 4)) & 0xF) * 0x11) as u8;
                                decoded[(y * width + x) * 4 + 3] = a;
                            }
                        }
                    }
                    offset += 16;
                }
            }
            Ok(decoded)
        }
        TextureFormat::DXT5 => {
            if is_xbox360 {
                swap_u16_pairs(raw);
            }
            normalize_dxt_colors(raw);
            decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_bc3(raw, width, height, dst)
            })
        }
        TextureFormat::RGBA4444 => {
            for i in 0..px_count.min(raw.len() / 2) {
                let p = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
                let a = (p & 0xF) as u8;
                let b = ((p >> 4) & 0xF) as u8;
                let g = ((p >> 8) & 0xF) as u8;
                let r = ((p >> 12) & 0xF) as u8;
                out[i * 4] = (r << 4) | r;
                out[i * 4 + 1] = (g << 4) | g;
                out[i * 4 + 2] = (b << 4) | b;
                out[i * 4 + 3] = (a << 4) | a;
            }
            Ok(out)
        }
        TextureFormat::RHalf => {
            for i in 0..px_count.min(raw.len() / 2) {
                let r = f16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]).to_f32();
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGHalf => {
            for i in 0..px_count.min(raw.len() / 4) {
                let r = f16::from_le_bytes([raw[i * 4], raw[i * 4 + 1]]).to_f32();
                let g = f16::from_le_bytes([raw[i * 4 + 2], raw[i * 4 + 3]]).to_f32();
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 1] = f32_to_u8_round(g);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGBAHalf => {
            for i in 0..px_count.min(raw.len() / 8) {
                let r = f16::from_le_bytes([raw[i * 8], raw[i * 8 + 1]]).to_f32();
                let g = f16::from_le_bytes([raw[i * 8 + 2], raw[i * 8 + 3]]).to_f32();
                let b = f16::from_le_bytes([raw[i * 8 + 4], raw[i * 8 + 5]]).to_f32();
                let a = f16::from_le_bytes([raw[i * 8 + 6], raw[i * 8 + 7]]).to_f32();
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 1] = f32_to_u8_round(g);
                out[i * 4 + 2] = f32_to_u8_round(b);
                out[i * 4 + 3] = f32_to_u8_round(a);
            }
            Ok(out)
        }
        TextureFormat::RFloat => {
            for i in 0..px_count.min(raw.len() / 4) {
                let r = f32::from_le_bytes(raw[i * 4..i * 4 + 4].try_into().unwrap());
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGFloat => {
            for i in 0..px_count.min(raw.len() / 8) {
                let r = f32::from_le_bytes(raw[i * 8..i * 8 + 4].try_into().unwrap());
                let g = f32::from_le_bytes(raw[i * 8 + 4..i * 8 + 8].try_into().unwrap());
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 1] = f32_to_u8_round(g);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGBAFloat => {
            for i in 0..px_count.min(raw.len() / 16) {
                let r = f32::from_le_bytes(raw[i * 16..i * 16 + 4].try_into().unwrap());
                let g = f32::from_le_bytes(raw[i * 16 + 4..i * 16 + 8].try_into().unwrap());
                let b = f32::from_le_bytes(raw[i * 16 + 8..i * 16 + 12].try_into().unwrap());
                let a = f32::from_le_bytes(raw[i * 16 + 12..i * 16 + 16].try_into().unwrap());
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 1] = f32_to_u8_round(g);
                out[i * 4 + 2] = f32_to_u8_round(b);
                out[i * 4 + 3] = f32_to_u8_round(a);
            }
            Ok(out)
        }
        TextureFormat::YUY2 => {
            let half_w = width / 2;
            let mut src = 0usize;
            for y in 0..height {
                for x in 0..half_w {
                    if src + 4 > raw.len() {
                        break;
                    }
                    let y0 = raw[src] as i32;
                    let u0 = raw[src + 1] as i32;
                    let y1 = raw[src + 2] as i32;
                    let v0 = raw[src + 3] as i32;
                    src += 4;
                    let d = u0 - 128;
                    let e = v0 - 128;
                    for (k, yv) in [y0, y1].into_iter().enumerate() {
                        let c = yv - 16;
                        let r = ((298 * c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
                        let g = ((298 * c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
                        let b = ((298 * c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
                        let idx = (y * width + x * 2 + k) * 4;
                        out[idx] = r;
                        out[idx + 1] = g;
                        out[idx + 2] = b;
                        out[idx + 3] = 255;
                    }
                }
            }
            Ok(out)
        }
        TextureFormat::RGB9e5Float => {
            for i in 0..px_count.min(raw.len() / 4) {
                let n = i32::from_le_bytes(raw[i * 4..i * 4 + 4].try_into().unwrap());
                let scale = ((n >> 27) & 0x1F) - 24;
                let scalef = 2.0f32.powi(scale);
                let b = ((n >> 18) & 0x1FF) as f32 * scalef;
                let g = ((n >> 9) & 0x1FF) as f32 * scalef;
                let r = (n & 0x1FF) as f32 * scalef;
                out[i * 4] = f32_to_u8_round(r);
                out[i * 4 + 1] = f32_to_u8_round(g);
                out[i * 4 + 2] = f32_to_u8_round(b);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::BC4 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_bc4(raw, width, height, dst)
        }),
        TextureFormat::BC5 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_bc5(raw, width, height, dst)
        }),
        TextureFormat::BC6H => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_bc6(raw, width, height, dst, false)
        }),
        TextureFormat::BC7 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_bc7(raw, width, height, dst)
        }),
        TextureFormat::DXT1Crunched
        | TextureFormat::DXT5Crunched
        | TextureFormat::ETC_RGB4Crunched
        | TextureFormat::ETC2_RGBA8Crunched => {
            decode_crunch_format(raw, width, height, format, version)
        }
        TextureFormat::PVRTC_RGB2 | TextureFormat::PVRTC_RGBA2 => {
            decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_pvrtc_2bpp(raw, width, height, dst)
            })
        }
        TextureFormat::PVRTC_RGB4 | TextureFormat::PVRTC_RGBA4 => {
            decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_pvrtc_4bpp(raw, width, height, dst)
            })
        }
        TextureFormat::ETC_RGB4 | TextureFormat::ETC_RGB4_3DS => {
            decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_etc1(raw, width, height, dst)
            })
        }
        TextureFormat::ATC_RGB4 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_atc_rgb4(raw, width, height, dst)
        }),
        TextureFormat::ATC_RGBA8 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_atc_rgba8(raw, width, height, dst)
        }),
        TextureFormat::EAC_R => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_eacr(raw, width, height, dst)
        }),
        TextureFormat::EAC_R_SIGNED => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_eacr_signed(raw, width, height, dst)
        }),
        TextureFormat::EAC_RG => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_eacrg(raw, width, height, dst)
        }),
        TextureFormat::EAC_RG_SIGNED => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_eacrg_signed(raw, width, height, dst)
        }),
        TextureFormat::ETC2_RGB => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_etc2_rgb(raw, width, height, dst)
        }),
        TextureFormat::ETC2_RGBA1 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_etc2_rgba1(raw, width, height, dst)
        }),
        TextureFormat::ETC2_RGBA8 | TextureFormat::ETC_RGBA8_3DS => {
            decode_t2d_u32(width, height, |dst| {
                texture2ddecoder::decode_etc2_rgba8(raw, width, height, dst)
            })
        }
        TextureFormat::ASTC_RGB_4x4
        | TextureFormat::ASTC_RGBA_4x4
        | TextureFormat::ASTC_HDR_4x4 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_astc(raw, width, height, 4, 4, dst)
        }),
        TextureFormat::ASTC_RGB_5x5
        | TextureFormat::ASTC_RGBA_5x5
        | TextureFormat::ASTC_HDR_5x5 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_astc(raw, width, height, 5, 5, dst)
        }),
        TextureFormat::ASTC_RGB_6x6
        | TextureFormat::ASTC_RGBA_6x6
        | TextureFormat::ASTC_HDR_6x6 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_astc(raw, width, height, 6, 6, dst)
        }),
        TextureFormat::ASTC_RGB_8x8
        | TextureFormat::ASTC_RGBA_8x8
        | TextureFormat::ASTC_HDR_8x8 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_astc(raw, width, height, 8, 8, dst)
        }),
        TextureFormat::ASTC_RGB_10x10
        | TextureFormat::ASTC_RGBA_10x10
        | TextureFormat::ASTC_HDR_10x10 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_astc(raw, width, height, 10, 10, dst)
        }),
        TextureFormat::ASTC_RGB_12x12
        | TextureFormat::ASTC_RGBA_12x12
        | TextureFormat::ASTC_HDR_12x12 => decode_t2d_u32(width, height, |dst| {
            texture2ddecoder::decode_astc(raw, width, height, 12, 12, dst)
        }),
        TextureFormat::RG16 => {
            for i in 0..px_count.min(raw.len() / 2) {
                out[i * 4] = raw[i * 2];
                out[i * 4 + 1] = raw[i * 2 + 1];
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::R8 => {
            for i in 0..px_count.min(raw.len()) {
                out[i * 4] = raw[i];
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RG32 => {
            for i in 0..px_count.min(raw.len() / 4) {
                let r = u16::from_le_bytes([raw[i * 4], raw[i * 4 + 1]]);
                let g = u16::from_le_bytes([raw[i * 4 + 2], raw[i * 4 + 3]]);
                out[i * 4] = downscale_16_to_8(r);
                out[i * 4 + 1] = downscale_16_to_8(g);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGB48 => {
            for i in 0..px_count.min(raw.len() / 6) {
                let r = u16::from_le_bytes([raw[i * 6], raw[i * 6 + 1]]);
                let g = u16::from_le_bytes([raw[i * 6 + 2], raw[i * 6 + 3]]);
                let b = u16::from_le_bytes([raw[i * 6 + 4], raw[i * 6 + 5]]);
                out[i * 4] = downscale_16_to_8(r);
                out[i * 4 + 1] = downscale_16_to_8(g);
                out[i * 4 + 2] = downscale_16_to_8(b);
                out[i * 4 + 3] = 255;
            }
            Ok(out)
        }
        TextureFormat::RGBA64 => {
            for i in 0..px_count.min(raw.len() / 8) {
                let r = u16::from_le_bytes([raw[i * 8], raw[i * 8 + 1]]);
                let g = u16::from_le_bytes([raw[i * 8 + 2], raw[i * 8 + 3]]);
                let b = u16::from_le_bytes([raw[i * 8 + 4], raw[i * 8 + 5]]);
                let a = u16::from_le_bytes([raw[i * 8 + 6], raw[i * 8 + 7]]);
                out[i * 4] = downscale_16_to_8(r);
                out[i * 4 + 1] = downscale_16_to_8(g);
                out[i * 4 + 2] = downscale_16_to_8(b);
                out[i * 4 + 3] = downscale_16_to_8(a);
            }
            Ok(out)
        }
        TextureFormat::PNG_32_RGBA
        | TextureFormat::PNG_24_RGB
        | TextureFormat::PNG_8_RGBA
        | TextureFormat::WebP_32
        | TextureFormat::WebP_24 => {
            let dyn_img = image::load_from_memory(raw)
                .map_err(|e| AssetStudioError::InvalidData(format!("Tuanjie image decode: {e}")))?;
            if dyn_img.width() as usize != width || dyn_img.height() as usize != height {
                return Err(AssetStudioError::InvalidData(
                    "Tuanjie image dimensions mismatch".into(),
                ));
            }
            Ok(dyn_img.to_rgba8().into_raw())
        }
        other => Err(AssetStudioError::Unsupported(format!(
            "unsupported TextureFormat: {other:?}"
        ))),
    }
}

/// DXT5nm normal map unpack matching AssetStudioMod `Texture2DConverter.UnpackNormal`.
fn unpack_normal_rgba(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let orig_r = px[0];
        let g = px[1];
        let orig_a = px[3];
        px[0] = orig_a;
        px[3] = orig_r;
        let vr = (orig_a as f64) * 2.0 - 255.0;
        let vg = (g as f64) * 2.0 - 255.0;
        let hyp_sqr = (vr * vr + vg * vg).min(255.0 * 255.0);
        let b = (((255.0 * 255.0 - hyp_sqr).sqrt() + 255.0) / 2.0).clamp(0.0, 255.0) as u8;
        px[2] = b;
    }
}

fn flip_vertical_rgba(rgba: &mut [u8], width: usize, height: usize) {
    let stride = width * 4;
    let mut row_tmp = vec![0u8; stride];
    for y in 0..(height / 2) {
        let top = y * stride;
        let bot = (height - 1 - y) * stride;
        row_tmp.copy_from_slice(&rgba[top..top + stride]);
        rgba.copy_within(bot..bot + stride, top);
        rgba[bot..bot + stride].copy_from_slice(&row_tmp);
    }
}

// Nintendo Switch Tegra X1 GOB deswizzler (exact port of Texture2DSwitchDeswizzler.cs)
const GOB_X_POSES: [usize; 32] = [
    0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 3, 3, 2, 2, 3, 3, 2, 2, 3, 3,
];
const GOB_Y_POSES: [usize; 32] = [
    0, 1, 0, 1, 2, 3, 2, 3, 4, 5, 4, 5, 6, 7, 6, 7, 0, 1, 0, 1, 2, 3, 2, 3, 4, 5, 4, 5, 6, 7, 6, 7,
];

/// Square block side in pixels and bytes per block for fixed-size formats.
/// A linear pixel has side 1. The same layout gives the Switch row pitch.
fn storage_block(fmt: TextureFormat) -> Option<(usize, usize)> {
    use TextureFormat::*;
    Some(match fmt {
        Alpha8 | R8 => (1, 1),
        ARGB4444 | RGB565 | R16 | RGBA4444 | RG16 | RHalf => (1, 2),
        RGB24 | BGR24 => (1, 3),
        RGBA32 | ARGB32 | BGRA32 | RG32 | RFloat | RGHalf | RGB9e5Float => (1, 4),
        RGB48 => (1, 6),
        RGBA64 | RGBAHalf | RGFloat => (1, 8),
        RGBAFloat => (1, 16),
        DXT1 | BC4 | ETC_RGB4 | ETC_RGB4_3DS | ETC2_RGB | ETC2_RGBA1 | EAC_R | EAC_R_SIGNED
        | ATC_RGB4 => (4, 8),
        DXT3 | DXT5 | BC5 | BC6H | BC7 | ETC2_RGBA8 | ETC_RGBA8_3DS | EAC_RG | EAC_RG_SIGNED
        | ATC_RGBA8 | ASTC_RGB_4x4 | ASTC_RGBA_4x4 | ASTC_HDR_4x4 => (4, 16),
        ASTC_RGB_5x5 | ASTC_RGBA_5x5 | ASTC_HDR_5x5 => (5, 16),
        ASTC_RGB_6x6 | ASTC_RGBA_6x6 | ASTC_HDR_6x6 => (6, 16),
        ASTC_RGB_8x8 | ASTC_RGBA_8x8 | ASTC_HDR_8x8 => (8, 16),
        ASTC_RGB_10x10 | ASTC_RGBA_10x10 | ASTC_HDR_10x10 => (10, 16),
        ASTC_RGB_12x12 | ASTC_RGBA_12x12 | ASTC_HDR_12x12 => (12, 16),
        _ => return None,
    })
}

fn switch_deswizzle(
    src: &[u8],
    width: usize,
    height: usize,
    fmt: TextureFormat,
    platform_blob: &[u8],
) -> Result<Vec<u8>> {
    let (side, bytes) = storage_block(fmt)
        .ok_or_else(|| AssetStudioError::Unsupported(format!("Switch layout for {fmt:?}")))?;
    let shift = u32::from_le_bytes(platform_blob[8..12].try_into().unwrap());
    if shift > 16 {
        return Err(AssetStudioError::InvalidData(
            "invalid Switch GOB height".into(),
        ));
    }
    let gobs_per_block = 1usize << shift;
    let pitch = width.div_ceil(side) * bytes;
    let rows = height.div_ceil(side);
    let gobs_x = pitch.div_ceil(64);
    let gobs_y = rows.div_ceil(8).next_multiple_of(gobs_per_block);
    let required = gobs_x * gobs_y * 512;
    if src.len() < required {
        return Err(AssetStudioError::UnexpectedEof(format!(
            "Switch surface needs {required} bytes, got {}",
            src.len()
        )));
    }

    // Each GOB covers 64 bytes across eight rows. Copy directly to the
    // unpadded mip, including partial sectors on the rightmost edge.
    let mut dst = vec![0; pitch * rows];
    for (index, gob) in src[..required].chunks_exact(512).enumerate() {
        let block = index / gobs_per_block;
        let x = (block % gobs_x) * 64;
        let y = (block / gobs_x * gobs_per_block + index % gobs_per_block) * 8;
        for (sector, chunk) in gob.chunks_exact(16).enumerate() {
            let col = x + 16 * GOB_X_POSES[sector];
            let row = y + GOB_Y_POSES[sector];
            if row < rows && col < pitch {
                let count = (pitch - col).min(16);
                let start = row * pitch + col;
                dst[start..start + count].copy_from_slice(&chunk[..count]);
            }
        }
    }
    Ok(dst)
}
