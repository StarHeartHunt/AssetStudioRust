#!/usr/bin/env python3
"""
Generate all desktop (macOS .icns, Windows .ico, Linux PNG set) and web
(favicon.ico, PNG favicons, apple-touch-icon, PWA icons, UI logo) assets
from a square source logo image.

Usage:
    python3 scripts/generate-icons.py <source_image>
"""

from __future__ import annotations

import io
import math
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent

APP_BUILD_DIR = ROOT / "app" / "build"
APP_LINUX_ICONS_DIR = APP_BUILD_DIR / "icons"
APP_PUBLIC_DIR = ROOT / "app" / "public"

# Uniform dark slate background inside the logo artwork (#23262f)
BG_RGB = (35, 38, 47)


def make_full_bleed_master(src: Image.Image) -> Image.Image:
    """
    Convert the source logo to a seamless full-bleed square RGB image by
    replacing the JPEG's white rounded-corner exterior with the exact
    interior dark background color (#23262f).
    """
    rgb = src.convert("RGB")
    w, h = rgb.size
    if w != h:
        side = min(w, h)
        left = (w - side) // 2
        top = (h - side) // 2
        rgb = rgb.crop((left, top, left + side, top + side))
        w = h = side

    # The original JPEG has white exterior corners outside a circular rounded
    # rect of radius ~0.142 * size. Replacing everything outside an inset
    # rounded rect of radius 0.156 * size cleanly eliminates all white corner
    # pixels and JPEG ringing without coming anywhere near the central artwork.
    radius = int(round(w * 0.156))
    inner_mask = Image.new("L", (w, h), 0)
    draw = ImageDraw.Draw(inner_mask)
    draw.rounded_rectangle((0, 0, w - 1, h - 1), radius=radius, fill=255)
    # Soft 2px feather across the uniform dark background for an invisible blend
    inner_mask = inner_mask.filter(ImageFilter.GaussianBlur(radius=1.5))

    bg_canvas = Image.new("RGB", (w, h), BG_RGB)
    return Image.composite(rgb, bg_canvas, inner_mask)


def create_squircle_mask(size: int, power: float = 5.0) -> Image.Image:
    """
    Build a high-precision, anti-aliased continuous-curvature squircle
    (superellipse |x|^p + |y|^p <= 1) alpha mask using analytic distance
    anti-aliasing.
    """
    mask = Image.new("L", (size, size), 0)
    px = mask.load()
    half = size / 2.0
    inv_half = 1.0 / half
    # Half-pixel AA transition width in normalized coordinates
    aa_px = 1.0

    for y in range(size):
        ny = abs((y + 0.5 - half) * inv_half)
        ny_p = ny ** power
        dny = power * (ny ** (power - 1.0)) if ny > 0 else 0.0
        for x in range(size):
            nx = abs((x + 0.5 - half) * inv_half)
            f = (nx ** power) + ny_p - 1.0
            if f <= -0.08:
                px[x, y] = 255
            elif f >= 0.08:
                px[x, y] = 0
            else:
                dnx = power * (nx ** (power - 1.0)) if nx > 0 else 0.0
                grad = math.hypot(dnx, dny)
                # Signed distance in pixels (positive inside, negative outside)
                dist_px = (-f / grad) * half if grad > 1e-9 else 0.0
                alpha = max(0.0, min(1.0, 0.5 + dist_px / aa_px))
                px[x, y] = int(round(alpha * 255))
    return mask


def render_full_bleed_squircle(
    master: Image.Image,
    size: int,
    power: float = 5.0,
    zoom: float = 1.0,
) -> Image.Image:
    """Render a full-bleed squircle RGBA icon at `size`x`size`."""
    src = master
    if zoom > 1.0:
        w, h = src.size
        crop_size = int(round(w / zoom))
        offset = (w - crop_size) // 2
        src = src.crop((offset, offset, offset + crop_size, offset + crop_size))

    resized = src.resize((size, size), Image.Resampling.LANCZOS).convert("RGBA")
    # Supersample mask at 4x for small sizes with exact area averaging (BOX, no ringing)
    ss = 4 if size <= 256 else 1
    mask = create_squircle_mask(size * ss, power=power)
    if ss > 1:
        mask = mask.resize((size, size), Image.Resampling.BOX)
    resized.putalpha(mask)
    return resized


def render_macos_hig_icon(master: Image.Image, size: int = 1024) -> Image.Image:
    """
    Render an Apple macOS HIG-compliant app icon:
    824x824 continuous-curvature squircle centered on a 1024x1024 transparent
    canvas (~10% optical inset) with a subtle downward drop shadow.
    """
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    # Official macOS Big Sur+ grid: 824 / 1024 = 0.8046875
    inner_size = int(round(size * 824 / 1024))
    pad = (size - inner_size) // 2

    squircle_img = render_full_bleed_squircle(master, inner_size, power=5.0)
    squircle_alpha = squircle_img.getchannel("A")

    # Subtle realistic drop shadow matching native macOS app icons
    shadow_layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    shadow_alpha = Image.new("L", (size, size), 0)
    shadow_offset_y = max(1, int(round(size * 12 / 1024)))
    shadow_alpha.paste(squircle_alpha, (pad, pad + shadow_offset_y))
    blur_radius = max(1.0, size * 16.0 / 1024.0)
    shadow_alpha = shadow_alpha.filter(ImageFilter.GaussianBlur(radius=blur_radius))
    # Scale shadow opacity to ~28%
    shadow_alpha = shadow_alpha.point(lambda v: int(round(v * 0.28)))
    shadow_layer.putalpha(shadow_alpha)

    canvas = Image.alpha_composite(canvas, shadow_layer)

    fg_layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    fg_layer.paste(squircle_img, (pad, pad))
    canvas = Image.alpha_composite(canvas, fg_layer)
    return canvas


def build_icns(mac_master_1024: Image.Image, out_icns: Path) -> None:
    """Build macOS .icns using Apple's native iconutil from a 10-size .iconset."""
    iconutil = shutil.which("iconutil")
    if not iconutil:
        raise RuntimeError("macOS 'iconutil' was not found in PATH.")

    sizes = [
        ("icon_16x16.png", 16),
        ("icon_16x16@2x.png", 32),
        ("icon_32x32.png", 32),
        ("icon_32x32@2x.png", 64),
        ("icon_128x128.png", 128),
        ("icon_128x128@2x.png", 256),
        ("icon_256x256.png", 256),
        ("icon_256x256@2x.png", 512),
        ("icon_512x512.png", 512),
        ("icon_512x512@2x.png", 1024),
    ]
    with tempfile.TemporaryDirectory(prefix="assetstudio_icns_") as tmp:
        iconset = Path(tmp) / "icon.iconset"
        iconset.mkdir()
        for name, px in sizes:
            img = (
                mac_master_1024
                if px == mac_master_1024.width
                else mac_master_1024.resize((px, px), Image.Resampling.LANCZOS)
            )
            img.save(iconset / name, format="PNG", optimize=True)

        subprocess.run(
            [iconutil, "-c", "icns", str(iconset), "-o", str(out_icns)],
            check=True,
        )


def encode_ico_bmp_frame(img: Image.Image) -> bytes:
    """
    Encode an RGBA Pillow image as a Microsoft-standard 32-bit BGRA ICO DIB
    frame (40-byte BITMAPINFOHEADER + bottom-up BGRA XOR bitmap + 4-byte-padded
    1-bit AND mask). Universally accepted by Windows Explorer, NSIS, resedit,
    and all browsers.
    """
    rgba = img.convert("RGBA")
    w, h = rgba.size
    raw = rgba.tobytes()

    # Build bottom-up BGRA XOR pixel data and 1-bit AND mask
    xor_rows = bytearray()
    and_stride = ((w + 31) // 32) * 4
    and_rows = bytearray()

    for y in range(h - 1, -1, -1):
        row_offset = y * w * 4
        and_row = bytearray(and_stride)
        for x in range(w):
            i = row_offset + x * 4
            r, g, b, a = raw[i], raw[i + 1], raw[i + 2], raw[i + 3]
            if a == 0:
                xor_rows.extend((0, 0, 0, 0))
                and_row[x >> 3] |= 0x80 >> (x & 7)
            else:
                xor_rows.extend((b, g, r, a))
        and_rows.extend(and_row)

    img_data_size = len(xor_rows) + len(and_rows)
    header = struct.pack(
        "<IIIHHIIIIII",
        40,             # biSize
        w,              # biWidth
        h * 2,          # biHeight (XOR + AND)
        1,              # biPlanes
        32,             # biBitCount
        0,              # biCompression (BI_RGB)
        img_data_size,  # biSizeImage
        0,              # biXPelsPerMeter
        0,              # biYPelsPerMeter
        0,              # biClrUsed
        0,              # biClrImportant
    )
    return header + bytes(xor_rows) + bytes(and_rows)


def encode_ico_png_frame(img: Image.Image) -> bytes:
    """Encode an RGBA Pillow image as a PNG payload for 256x256 Vista+ ICO entries."""
    buf = io.BytesIO()
    img.convert("RGBA").save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def save_multi_ico(master: Image.Image, sizes: list[int], out_ico: Path) -> None:
    """
    Save a multi-resolution Windows/favicon .ico file using standard 32bpp DIB
    (with XOR + AND masks) for <=128px entries and PNG compression for 256px.
    """
    entries: list[tuple[int, int, bytes]] = []
    for sz in sorted(sizes):
        # Slight 5% zoom on tiny <=32px icons keeps the AS mark extra crisp
        zoom = 1.05 if sz <= 32 else 1.0
        frame = render_full_bleed_squircle(master, sz, power=5.0, zoom=zoom)
        payload = encode_ico_png_frame(frame) if sz >= 256 else encode_ico_bmp_frame(frame)
        entries.append((sz, sz, payload))

    count = len(entries)
    ico_header = struct.pack("<HHH", 0, 1, count)
    dir_entries = bytearray()
    offset = 6 + count * 16
    blobs = bytearray()

    for w, h, payload in entries:
        dir_entries.extend(
            struct.pack(
                "<BBBBHHII",
                0 if w >= 256 else w,
                0 if h >= 256 else h,
                0,   # bColorCount
                0,   # bReserved
                1,   # wPlanes
                32,  # wBitCount
                len(payload),
                offset,
            )
        )
        blobs.extend(payload)
        offset += len(payload)

    out_ico.write_bytes(ico_header + bytes(dir_entries) + bytes(blobs))


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit("Usage: python3 scripts/generate-icons.py <source_image>")
    src_path = Path(sys.argv[1]).resolve()
    if not src_path.exists():
        raise FileNotFoundError(f"Source logo image not found: {src_path}")

    print(f"[generate-icons] Reading source logo: {src_path}")
    src_img = Image.open(src_path)
    master = make_full_bleed_master(src_img)

    APP_BUILD_DIR.mkdir(parents=True, exist_ok=True)
    APP_LINUX_ICONS_DIR.mkdir(parents=True, exist_ok=True)
    APP_PUBLIC_DIR.mkdir(parents=True, exist_ok=True)

    # 1. macOS HIG .icns + dev-mode Dock icon PNG
    print("[generate-icons] Building macOS HIG icon.icns and icon-mac.png ...")
    mac_1024 = render_macos_hig_icon(master, 1024)
    build_icns(mac_1024, APP_BUILD_DIR / "icon.icns")
    mac_1024.resize((512, 512), Image.Resampling.LANCZOS).save(
        APP_BUILD_DIR / "icon-mac.png", format="PNG", optimize=True
    )

    # 2. Windows multi-size .ico (electron-builder requires >= 256x256)
    print("[generate-icons] Building Windows build/icon.ico ...")
    save_multi_ico(
        master,
        sizes=[16, 24, 32, 48, 64, 128, 256],
        out_ico=APP_BUILD_DIR / "icon.ico",
    )

    # 3. Linux / Desktop PNG icon set
    print("[generate-icons] Building Linux build/icon.png and build/icons/*.png ...")
    full_1024 = render_full_bleed_squircle(master, 1024, power=5.0)
    full_1024.save(APP_BUILD_DIR / "icon.png", format="PNG", optimize=True)
    for sz in [16, 24, 32, 48, 64, 128, 256, 512, 1024]:
        zoom = 1.05 if sz <= 32 else 1.0
        img = (
            full_1024
            if sz == 1024
            else render_full_bleed_squircle(master, sz, power=5.0, zoom=zoom)
        )
        img.save(APP_LINUX_ICONS_DIR / f"{sz}x{sz}.png", format="PNG", optimize=True)

    # 4. Web site favicons, Apple Touch Icon, PWA icons & UI logo
    print("[generate-icons] Building Web favicons and UI logo assets in app/public/ ...")
    save_multi_ico(
        master,
        sizes=[16, 32, 48],
        out_ico=APP_PUBLIC_DIR / "favicon.ico",
    )
    render_full_bleed_squircle(master, 16, power=5.0, zoom=1.05).save(
        APP_PUBLIC_DIR / "favicon-16x16.png", format="PNG", optimize=True
    )
    render_full_bleed_squircle(master, 32, power=5.0, zoom=1.05).save(
        APP_PUBLIC_DIR / "favicon-32x32.png", format="PNG", optimize=True
    )
    # Apple Touch Icon MUST be opaque full-bleed square (iOS applies its own mask)
    master.resize((180, 180), Image.Resampling.LANCZOS).save(
        APP_PUBLIC_DIR / "apple-touch-icon.png", format="PNG", optimize=True
    )
    render_full_bleed_squircle(master, 192, power=5.0).save(
        APP_PUBLIC_DIR / "icon-192.png", format="PNG", optimize=True
    )
    render_full_bleed_squircle(master, 512, power=5.0).save(
        APP_PUBLIC_DIR / "icon-512.png", format="PNG", optimize=True
    )
    render_full_bleed_squircle(master, 256, power=5.0).save(
        APP_PUBLIC_DIR / "logo.png", format="PNG", optimize=True
    )

    print("[generate-icons] Done! Generated all desktop and web icons cleanly.")


if __name__ == "__main__":
    main()
