<p align="center">
  <img src="https://raw.githubusercontent.com/StarHeartHunt/AssetStudioRust/main/app/public/logo.png" alt="AssetStudioRust Logo" width="112" height="112" />
</p>

<h1 align="center">AssetStudioRust</h1>

A high-performance Unity & Tuanjie asset explorer, previewer, and exporter with a **pure-Rust core**, **Electron + Nuxt 4 (Vue 3)** desktop app, **CLI**, and a **100% client-side WebAssembly (WASM) web app**, faithfully aligned with [AssetStudio](https://github.com/Perfare/AssetStudio) and [AssetStudioMod](https://github.com/aelurum/AssetStudio).

> **Online Web Version (WebAssembly)**: Try it directly in your browser at **[starhearthunt.github.io/AssetStudioRust](https://starhearthunt.github.io/AssetStudioRust/)** — runs 100% locally in a Web Worker (your files never leave your device).

## Architecture

```
AssetStudioRust/
├── Cargo.toml                # Rust Cargo workspace root
├── pnpm-workspace.yaml       # pnpm workspace root (packages: ['app'])
├── package.json              # Root workspace scripts (Rust + App orchestration)
├── crates/
│   ├── assetstudio-core/     # Pure-Rust Unity binary parser & AssetsManager (native + wasm32)
│   ├── assetstudio-export/   # Pure-Rust decoders, preview builders, FBX/GLB/OBJ/Live2D/audio/image exporters
│   ├── assetstudio-napi/     # ABI-stable N-API native addon (app/native/assetstudio_napi.node)
│   ├── assetstudio-wasm/     # WebAssembly bindings (wasm-bindgen) for the online Web app
│   └── assetstudio-cli/      # CLI aligned with AssetStudioModCLI
├── app/                      # @assetstudio/app (Electron + Web WASM + Nuxt 4 + Vue 3 workspace package)
│   ├── electron/             # Main process (app:// protocol + IPC + N-API host) & Preload bridge
│   ├── src/                  # Nuxt 4 SPA (Vue 3, @tanstack/vue-virtual, Three.js, @lucide/vue, WASM Web Worker)
│   ├── native/               # Built N-API binary (assetstudio_napi.node)
│   ├── public/wasm/          # Built WebAssembly engine (assetstudio_wasm.js + assetstudio_wasm_bg.wasm)
│   ├── nuxt.config.ts
│   ├── tsconfig.json
│   └── package.json
└── scripts/
    ├── build-native.mjs      # Builds assetstudio-napi -> app/native/assetstudio_napi.node
    ├── build-wasm.mjs        # Builds assetstudio-wasm -> app/public/wasm/
    └── build-electron.mjs    # Bundles app/electron/{main,preload}.ts -> app/dist-electron/
```

## Key Features

- **Wide Unity Version Coverage**: Unity **1.2 – 7000.0** and **Tuanjie 1.0 – 1.10**
  - `SerializedFile` formats v2–v3 and v5–v26 (including v23 `ExtractedTypeTreeSupport` `tthm`, v24 `IndependentTypeTreeVersion`, v26 `SharedSubTreeSupport`, legacy v5–v9 recursive TypeTrees; v1 and v4 are unsupported)
  - `UnityFS` (v6–v9, `BlocksInfoAtTheEnd`, UnityCN detection, fake-header & multi-bundle loading), `UnityWeb`, `UnityRaw`, `UnityWebData1.0`, `TuanjieWebData1.0`
  - Compression: LZ4, LZ4HC, LZMA, Zstd, Oodle, GZip, Brotli, Zip/APK, `.split0` auto-merging, disk-cache decompression
  - Unity 6000.6+ `cah:/` external resource path resolution & `.asmo` Game Options presets
- **Pure-Rust Media & 3D Decoders / Exporters** (zero native C/C++ runtime DLLs required):
  - **Texture2D / Texture2DArray**: 60+ `TextureFormat`s (BC1–BC7, ASTC, ATC, ETC1/ETC2/EAC, PVRTC, Crunch, UnityCrunch, Switch Tegra GOB deswizzle, DXT5nm normal unpack) → PNG / WebP / TGA / BMP / JPEG
  - **Sprite**: `SpriteAtlas` resolution, rotation/flip undo, tight polygon clipping, original canvas padding, alpha mask blending (`Off` / `On` / `Preview` / `MaskOnly`)
  - **AudioClip**: Pure-Rust FSB5 extraction + Symphonia transcoding to PCM16 WAV, legacy Unity <2.6 raw WAV header synthesis
  - **Mesh / Models / Animation**: OBJ, pure-Rust **FBX 7.4 / 7.5** (Binary & ASCII, skins, bind poses, blend shapes, animation curves with Euler unroll filter), and **glTF 2.0 Binary (`.glb`)**
  - **Shader**: Unity <5.3, 5.3–5.4 LZ4 blob, 5.5–6000+ ShaderLab reconstruction (including 2022+ `m_PlayerSubPrograms` & TypeTree parsing), exact pure-Rust SMOL-V decoder, and **Naga** SPIR-V → readable GLSL / HLSL / WGSL decompilation (with SPIR-V disassembly fallback)
  - **MonoBehaviour**: Pure-Rust `.NET` Managed / DummyDll TypeTree generation (`unity-typetree-gen`)
  - **Live2D Cubism (SDK 3.0 – 5.3)**: `.moc3` inspection & full model export (`.moc3`, textures, `.model3.json`, `.cdi3.json`, expressions, motions)
- **Desktop UX Aligned with AssetStudio / AssetStudioMod**:
  - Menu bar (`File`, `Options`, `Model`, `Export`, `Filter Type`, `Debug`, `About`, right-aligned `Theme`)
  - Resizable split-pane with virtualized `Asset List` (Alphanum natural sorting, `Include`/`Exclude`/`RegexName`/`RegexContainer` filter modes, click-ordered `AnimationClip` selection), `Scene Hierarchy` (cascading checkboxes & Enter-cycle search), and `Asset Classes`
  - Interactive `Preview` (pan/zoom Texture & Sprite viewer, Three.js 3D Mesh viewport with CadetBlue lighting, WebAudio waveform Audio player, live `@font-face` Font specimen, Shader/Text viewer, Live2D info) and `Dump` (plain text + chunked JSON Tree View)
  - Drag & drop files, folders, APKs, or `.asmo` files anywhere on the window

## Preview Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl + R / G / B / A` | Toggle Texture / Sprite RGBA channels |
| `Ctrl + M` | Cycle Sprite alpha mask mode (`Off` / `On` / `Preview` / `MaskOnly`) |
| `Ctrl + W` | Cycle 3D Mesh wireframe mode (`Fill` / `Wireframe` / `Fill + Wire`) |
| `Ctrl + S` | Toggle 3D Mesh shading vs vertex colors |
| `Ctrl + N` | Toggle 3D Mesh embedded normals vs recalculated smooth normals |

## Build & Run

### Prerequisites
- Rust toolchain (1.88+ / Edition 2024)
- Node.js 20+ and `pnpm`

### 1. Build Native Rust Addon & Run Tests
```bash
cargo test --workspace
pnpm run build:native -- --release
```

### 2. Install Frontend Dependencies & Launch Desktop App
```bash
pnpm install
pnpm run start          # Builds Electron + Nuxt 4 SPA and launches Electron
# Or for hot-reload development:
pnpm run dev
```

### 3. Build & Run Web (WebAssembly) Version
```bash
rustup target add wasm32-unknown-unknown
# Install wasm-bindgen-cli matching Cargo.lock version (e.g. 0.2.130)
pnpm run build:wasm -- --release
pnpm run dev:web        # Local browser dev server at http://localhost:3000
# Or generate a deployable static site (app/.output/public):
pnpm run build:web
# For GitHub Pages subpath deployment:
NUXT_APP_BASE_URL=/AssetStudioRust/ pnpm run build:web
```

> **Note on WebAssembly vs Desktop**: The Web version runs the exact same Rust engine inside a Web Worker with zero server uploads. Single-asset exports download directly; multi-file exports (folders, FBX + textures, Live2D, batch exports, archive extraction) are packaged into a `.zip` in-browser. Desktop/CLI additionally supports disk-cache bundle decompression for multi-GB bundles, multi-threaded Rayon exports, and FSB5 Vorbis transcoding.

### 4. CLI Usage
```bash
pnpm run build:cli
./target/release/assetstudio-cli <input_path> -m info
./target/release/assetstudio-cli <input_path> -m export -o <out_dir> -t tex2d,audio,mesh
./target/release/assetstudio-cli <input_path> -m splitObjects -o <out_dir> --glb
./target/release/assetstudio-cli <input_path> -m live2d -o <out_dir>
./target/release/assetstudio-cli <bundle_path> -m extract -o <out_dir>
./target/release/assetstudio-cli <input_path> -m xml -o <out_dir>
```
