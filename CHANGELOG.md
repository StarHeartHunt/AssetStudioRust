# Changelog

All notable changes to **AssetStudioRust** will be documented in this file.

The format follows [Conventional Commits](https://www.conventionalcommits.org/), grouped by **Backend (Rust)**, **Frontend (Electron / Nuxt)**, and **Build, CI & Other**.

## [v0.1.1](https://github.com/StarHeartHunt/AssetStudioRust/compare/v0.1.0...v0.1.1) - 2026-12-13

### 🦀 Backend (Rust Core / Export / N-API / CLI)

#### 🚀 Features

- *(napi)* Move heavy engine operations to background AsyncTasks with revision guards ([b10adff](https://github.com/StarHeartHunt/AssetStudioRust/commit/b10adff449fe9c596206097e611782d18b7012ae))
- *(export)* Add transactional session loading and exact 64-bit PathID serialization ([92c2c40](https://github.com/StarHeartHunt/AssetStudioRust/commit/92c2c403b22380aeb178d38c19806a830e6496c1))
- *(fbx)* Support FBX 7.5 64-bit binary, full glTF 2.0 scenes, and robust model binding ([ff4b86d](https://github.com/StarHeartHunt/AssetStudioRust/commit/ff4b86d66c5df4caef84e7612a0dd9e764317844))

#### 🐛 Bug Fixes

- *(wasm)* Harden archive extraction paths, error reporting, and Lzham support ([cf1f3ac](https://github.com/StarHeartHunt/AssetStudioRust/commit/cf1f3ac9ee97c67e0456d2b619e2b26a9ec2fa26))
- *(cli)* Harden flag validation, archive extraction, exit codes, and add CLI tests ([00f98d0](https://github.com/StarHeartHunt/AssetStudioRust/commit/00f98d03b6e85471468badf7e4caf8b6eeb6e811))
- *(export)* Add overwrite protection and deterministic parallel asset export ([c0e069b](https://github.com/StarHeartHunt/AssetStudioRust/commit/c0e069bc3b141c274a1154367c02c552e0db7e25))
- *(live2d)* Harden model boundary matching, Cubism motion curves, and fade export ([056929f](https://github.com/StarHeartHunt/AssetStudioRust/commit/056929f49578c12f8c461d1bbefdd035ff90b4f2))
- *(export)* Add path containment, symlink checks, and overwrite-safe sinks ([efe55ca](https://github.com/StarHeartHunt/AssetStudioRust/commit/efe55ca107f2723d745c0661fe18a26b3342a17d))
- *(core)* Harden archive extraction, resource scoping, split loading, and limits ([d32e311](https://github.com/StarHeartHunt/AssetStudioRust/commit/d32e31157c62b806d05618cc344ed1e1f12d3f39))

#### 🧪 Testing

- *(export)* Add comprehensive regression suite for core, export, FBX/glTF, and Live2D ([5519a2c](https://github.com/StarHeartHunt/AssetStudioRust/commit/5519a2c0b0b8b96f6f0cbd7b92377c191a05a74d))

### 🎨 Frontend (Electron / Nuxt / Vue)

#### 🚀 Features

- *(electron)* Adapt IPC handlers to async N-API engine and lossless JSON dumps ([6cef7fb](https://github.com/StarHeartHunt/AssetStudioRust/commit/6cef7fba5327b9c5eb2f5849ede6a9047a1192eb))
- *(app)* Preserve 64-bit integers in JSON dumps and PathID types ([f0335ef](https://github.com/StarHeartHunt/AssetStudioRust/commit/f0335efb7e004fe23c6d167f3b01a1bbfec07b34))

#### 🐛 Bug Fixes

- *(ui)* Serialize session transitions, guard stale async updates, and update dialogs ([d6253f7](https://github.com/StarHeartHunt/AssetStudioRust/commit/d6253f758777c283915c989e97d78105c407df40))

#### ⚡ Performance

- *(web)* Stream large file batches to WASM worker and release virtual files ([f1a87e4](https://github.com/StarHeartHunt/AssetStudioRust/commit/f1a87e4c551f5a95a5b7f2af500ee6137debab67))

#### 🚜 Refactor

- *(app)* Replace hand-rolled lossless JSON parser with native JSON.parse context.source and JSON.rawJSON ([5c251f4](https://github.com/StarHeartHunt/AssetStudioRust/commit/5c251f4c9ac2be0dc60affd41cbed6d1ac6d46e9))

### 🔧 Build, CI & Other

#### 📚 Documentation

- Update README for SerializedFile versions, FBX 7.5, and Rust 1.88 MSRV ([60b479b](https://github.com/StarHeartHunt/AssetStudioRust/commit/60b479b0b02c9bb739c141e9d5b9f34bf176b178))

#### ⚙️ Build & CI

- *(ci)* Bump Rust MSRV to 1.88 and add MSRV CI check ([22ba10a](https://github.com/StarHeartHunt/AssetStudioRust/commit/22ba10a4d76e7b5c40f83c51ae55acf2beb305b0))

## [v0.1.0](https://github.com/StarHeartHunt/AssetStudioRust/releases/tag/v0.1.0) - 2026-12-12

### 🦀 Backend (Rust Core / Export / N-API / CLI)

#### 🚀 Features

- *(wasm)* Add client-side WebAssembly web app and GitHub Pages deployment ([61eb369](https://github.com/StarHeartHunt/AssetStudioRust/commit/61eb36997ecb136944e080b3f528a6c92f7f12da))
- *(shader)* Support Unity 2021-6000+ shaders and Naga SPIR-V decompilation ([c5ceacf](https://github.com/StarHeartHunt/AssetStudioRust/commit/c5ceacf247bf3d4fe72c5087caf82eff8671c330))

### 🎨 Frontend (Electron / Nuxt / Vue)

#### 🐛 Bug Fixes

- *(app)* Unwrap Vue reactive proxies before Electron IPC calls ([9df6a88](https://github.com/StarHeartHunt/AssetStudioRust/commit/9df6a88f7641fc57bf19b71d47419c18b7a98462))

#### 🚜 Refactor

- *(app)* Read app version dynamically from package.json ([7eac9ee](https://github.com/StarHeartHunt/AssetStudioRust/commit/7eac9ee48fb63dc058e1a59a9882e3496b5164b3))

#### 💼 Other

- *(app)* Configure @nuxt/eslint stylistic and pre-commit hook ([d2c44c5](https://github.com/StarHeartHunt/AssetStudioRust/commit/d2c44c5f13d04df7a9cca0e26f93f37e28f88e3a))

### 🔧 Build, CI & Other

#### 🚀 Features

- *(branding)* Add custom AssetStudioRust app icons, web favicons, and UI logos ([b5bb119](https://github.com/StarHeartHunt/AssetStudioRust/commit/b5bb119c73b3ed21884aa1dbffac1773753c3c0f))
- Initial AssetStudioRust (Rust core + Electron Nuxt 4 Vue 3 app) ([20ce1ef](https://github.com/StarHeartHunt/AssetStudioRust/commit/20ce1efd685be71af0bd5e5a46cac4effb1e2471))

#### 🐛 Bug Fixes

- *(build)* Scope executableName to Linux so macOS and Windows use AssetStudioRust ([6a717e5](https://github.com/StarHeartHunt/AssetStudioRust/commit/6a717e5a9efd83a16a2830cd8a6bb7b790a7c34c))
- *(ci)* Use macos-latest runner and set executableName for Linux AppImage ([bcffe77](https://github.com/StarHeartHunt/AssetStudioRust/commit/bcffe77dde16029750456a33f87dd4fc3028af4f))
- *(build)* Allocate fresh inode and ad-hoc sign native addon on macOS ([1440268](https://github.com/StarHeartHunt/AssetStudioRust/commit/1440268041f4b3e1c554342a5e81465f50b9e119))

#### ⚙️ Build & CI

- *(release)* Add crates.io publishing, macOS signing/notarization, and download table ([7448aaf](https://github.com/StarHeartHunt/AssetStudioRust/commit/7448aafdb6d89fc1966ff3aa8483abd2f39ad69d))
- *(release)* Add git-cliff changelog, release script, and gated tag workflow ([d0c1108](https://github.com/StarHeartHunt/AssetStudioRust/commit/d0c1108ae7806c0b8dda675b9b4a3927fa2cb719))
- Add GitHub Actions workflows for CI and 3-platform desktop/CLI builds ([883da1f](https://github.com/StarHeartHunt/AssetStudioRust/commit/883da1f14139821bbe588d31caf44cd71d3edd3f))
- Add electron-builder packaging and cross-target native build support ([d22f919](https://github.com/StarHeartHunt/AssetStudioRust/commit/d22f9192b4f08be4658bfc35314cbb14481113d8))

#### 💼 Other

- *(branding)* Archive high-res source logo under assets/ ([00feebe](https://github.com/StarHeartHunt/AssetStudioRust/commit/00feebeca71e6bb2193634d1fb28da05154244e8))
- *(deps)* Upgrade app dependencies and migrate to @lucide/vue ([b790481](https://github.com/StarHeartHunt/AssetStudioRust/commit/b790481d6b4726cf7562bdf1412083502f8d3a86))
- Pin Node 26 and pnpm 12.16.1, upgrade Electron to v45 ([119c9b1](https://github.com/StarHeartHunt/AssetStudioRust/commit/119c9b1a0c795d1c6b395179e150926d9d1ae5a8))

<!-- generated by git-cliff -->
