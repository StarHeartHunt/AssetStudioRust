<script setup lang="ts">
import { X } from '@lucide/vue'

const { state, appVersion, logoUrl, isWeb } = useAssetStudio()
</script>

<template>
  <div class="as-modal-backdrop" @mousedown.self="state.openDialog = null">
    <div class="as-modal" style="width: 520px">
      <div class="as-modal-header">
        <span>About AssetStudioRust</span>
        <button class="as-btn" style="padding: 0 6px" @click="state.openDialog = null">
          <X :size="14" />
        </button>
      </div>

      <div class="as-modal-body" style="user-select: text">
        <div style="display: flex; align-items: center; gap: 14px">
          <img
            :src="logoUrl"
            alt="AssetStudioRust Logo"
            width="56"
            height="56"
            draggable="false"
            style="width: 56px; height: 56px; flex-shrink: 0; filter: drop-shadow(0 3px 10px rgba(0, 0, 0, 0.22))"
          >
          <div>
            <div style="font-size: 16px; font-weight: 700">
              AssetStudioRust v{{ appVersion }}
            </div>
            <div style="color: var(--text-muted); margin-top: 2px">
              <template v-if="isWeb">
                High-performance pure-Rust core compiled to WebAssembly + Nuxt 4 / Vue 3, running 100% locally in your browser.
              </template>
              <template v-else>
                High-performance Rust core + Electron + Nuxt 4 / Vue 3 reimplementation aligned with AssetStudio &amp; AssetStudioMod.
              </template>
            </div>
          </div>
        </div>

        <fieldset class="as-fieldset">
          <legend>Engine Capabilities</legend>
          <div style="line-height: 1.55; font-size: 12px">
            <div><strong>Unity Versions:</strong> Unity 1.2 – 7000.0 &amp; Tuanjie 1.0 – 1.10 (SerializedFile v1 – v26, UnityFS/UnityWeb/UnityRaw, UnityWebData1.0, TuanjieWebData1.0)</div>
            <div><strong>Compression:</strong> LZ4, LZ4HC, LZMA, Zstd, Oodle, GZip, Brotli, Zip/APK, split files</div>
            <div><strong>Media &amp; 3D:</strong> 60+ TextureFormats (BC1–7, ASTC, ETC/EAC, PVRTC, Crunch, Switch GOB), Sprites &amp; Alpha Masks, FSB5 + Symphonia Audio, Pure-Rust FBX 7.4 &amp; glTF/GLB, ShaderLab + SMOL-V/SPIR-V, Live2D Cubism 3.0–5.3</div>
          </div>
        </fieldset>

        <fieldset class="as-fieldset">
          <legend>Preview Keyboard Shortcuts</legend>
          <div style="display: grid; grid-template-columns: auto 1fr; gap: 4px 14px; font-size: 12px">
            <code>Ctrl + R / G / B / A</code><span>Toggle Texture / Sprite RGBA color channels</span>
            <code>Ctrl + M</code><span>Cycle Sprite alpha mask mode (Off / On / Preview / MaskOnly)</span>
            <code>Ctrl + W</code><span>Cycle 3D Mesh wireframe mode (Fill / Wire / Fill+Wire)</span>
            <code>Ctrl + S</code><span>Toggle 3D Mesh shading vs vertex colors</span>
            <code>Ctrl + N</code><span>Toggle 3D Mesh embedded vs smooth recalculated normals</span>
          </div>
        </fieldset>
      </div>

      <div class="as-modal-footer">
        <button class="as-btn primary" @click="state.openDialog = null">
          Close
        </button>
      </div>
    </div>
  </div>
</template>
