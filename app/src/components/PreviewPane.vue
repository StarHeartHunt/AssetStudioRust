<script setup lang="ts">
import { ref, computed, watch, onBeforeUnmount } from 'vue'
import { ZoomIn, ZoomOut, Maximize, Copy, FolderOpen, FileUp, Sparkles } from '@lucide/vue'
import type { SpriteMaskMode } from '~/types/assetstudio'

const { state, logoUrl, isWeb, loadPreview, loadPaths, jumpToAssets, runExportLive2D } = useAssetStudio()

// Texture / Sprite pan & zoom state
const zoom = ref(1)
const panX = ref(0)
const panY = ref(0)
const fitMode = ref(true)
const showCheckerboard = ref(true)
const panning = ref(false)
let panStartX = 0
let panStartY = 0

// Text viewer word wrap
const wrapText = ref(false)

// Font dynamic @font-face specimen state
const fontFamilyName = ref<string | null>(null)
const fontBlobUrl = ref<string | null>(null)
const fontSampleText = ref('The quick brown fox jumps over the lazy dog. 0123456789 !@#$%^&*() 你好世界 こんにちは')

const selectedClass = computed(() =>
  state.selectedClassId !== null
    ? state.classStructures.find(c => c.id === state.selectedClassId) ?? null
    : null
)

const infoLines = computed<string[]>(() => {
  if (!state.displayInfo || !state.previewPayload) return []
  if ('info_lines' in state.previewPayload && Array.isArray(state.previewPayload.info_lines)) {
    return state.previewPayload.info_lines
  }
  return []
})

// Reset fit when switching to a new asset
watch(
  () => state.lastSelectedAssetId,
  () => {
    fitMode.value = true
    zoom.value = 1
    panX.value = 0
    panY.value = 0
  }
)

// Load @font-face when Font preview payload arrives
function cleanupFont() {
  if (fontBlobUrl.value) {
    URL.revokeObjectURL(fontBlobUrl.value)
    fontBlobUrl.value = null
  }
  fontFamilyName.value = null
}

watch(
  () => state.previewPayload,
  async (payload) => {
    cleanupFont()
    if (payload?.kind === 'Font' && payload.font_base64) {
      try {
        const bin = atob(payload.font_base64)
        const bytes = new Uint8Array(bin.length)
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i)
        const mime = payload.format === 'otf' ? 'font/otf' : 'font/ttf'
        const url = URL.createObjectURL(new Blob([bytes], { type: mime }))
        fontBlobUrl.value = url
        const family = `ASPreviewFont_${Date.now()}`
        const face = new FontFace(family, `url(${url})`)
        await face.load()
        document.fonts.add(face)
        fontFamilyName.value = family
      } catch {
        fontFamilyName.value = null
      }
    }
  },
  { immediate: true }
)

onBeforeUnmount(cleanupFont)

function toggleChannel(idx: 0 | 1 | 2 | 3) {
  const next = [...state.textureChannels] as [boolean, boolean, boolean, boolean]
  next[idx] = !next[idx]
  state.textureChannels = next
  if (state.lastSelectedAssetId !== null) {
    void loadPreview(state.lastSelectedAssetId)
  }
}

function toggleSpriteKeepOrig() {
  state.spriteKeepOrigSize = !state.spriteKeepOrigSize
  if (state.lastSelectedAssetId !== null) void loadPreview(state.lastSelectedAssetId)
}

function toggleSpriteBorder() {
  state.spriteShowBorder = !state.spriteShowBorder
  if (state.lastSelectedAssetId !== null) void loadPreview(state.lastSelectedAssetId)
}

function onMaskModeChange(e: Event) {
  state.spriteMaskMode = (e.target as HTMLSelectElement).value as SpriteMaskMode
  if (state.lastSelectedAssetId !== null) void loadPreview(state.lastSelectedAssetId)
}

function onShaderTargetChange(e: Event) {
  state.shaderTarget = (e.target as HTMLSelectElement).value as 'glsl' | 'hlsl' | 'wgsl' | 'spirv'
  if (state.lastSelectedAssetId !== null) void loadPreview(state.lastSelectedAssetId)
}

function zoomIn() {
  fitMode.value = false
  zoom.value = Math.min(32, +(zoom.value * 1.25).toFixed(3))
}
function zoomOut() {
  fitMode.value = false
  zoom.value = Math.max(0.05, +(zoom.value / 1.25).toFixed(3))
}
function reset1to1() {
  fitMode.value = false
  zoom.value = 1
  panX.value = 0
  panY.value = 0
}
function resetFit() {
  fitMode.value = true
  zoom.value = 1
  panX.value = 0
  panY.value = 0
}

function onImageWheel(e: WheelEvent) {
  e.preventDefault()
  fitMode.value = false
  const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15
  zoom.value = Math.max(0.05, Math.min(32, zoom.value * factor))
}

function onImagePointerDown(e: PointerEvent) {
  if (e.button !== 0) return
  panning.value = true
  panStartX = e.clientX - panX.value
  panStartY = e.clientY - panY.value;
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
}

function onImagePointerMove(e: PointerEvent) {
  if (!panning.value) return
  fitMode.value = false
  panX.value = e.clientX - panStartX
  panY.value = e.clientY - panStartY
}

function onImagePointerUp(e: PointerEvent) {
  panning.value = false
  try {
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId)
  } catch {
    // ignore
  }
}

function copyText(text: string) {
  void window.assetStudio.copyText(text)
  state.statusText = 'Copied to clipboard.'
}

async function quickLoadFile() {
  const files = await window.assetStudio.openFiles({ title: 'Load Unity file(s) / AssetBundle(s)' })
  if (files.length) await loadPaths(files)
}

async function quickLoadFolder() {
  const folder = await window.assetStudio.openFolder('Load folder')
  if (folder) await loadPaths([folder])
}

const channelNames = ['R', 'G', 'B', 'A'] as const
</script>

<template>
  <div class="as-tab-body">
    <!-- Class Structure View (when clicking an item in Asset Classes tab) -->
    <template v-if="selectedClass">
      <div class="as-toolbar">
        <span style="font-weight: 600">
          {{ selectedClass.type_name }} (ID {{ selectedClass.type_id }}) · Unity {{ selectedClass.unity_version }}
        </span>
        <div style="flex: 1" />
        <button class="as-btn" @click="copyText(selectedClass.structure)">
          <Copy :size="12" /> Copy Structure
        </button>
      </div>
      <pre class="as-code-view">{{ selectedClass.structure }}</pre>
    </template>

    <!-- Preview Disabled -->
    <div
      v-else-if="!state.enablePreview"
      style="flex: 1; display: flex; align-items: center; justify-content: center; color: var(--text-muted)"
    >
      Preview is disabled (enable via Options → Enable preview).
    </div>

    <!-- Loading -->
    <div
      v-else-if="state.previewLoading"
      style="flex: 1; display: flex; align-items: center; justify-content: center; color: var(--text-muted)"
    >
      Loading preview...
    </div>

    <!-- Empty Welcome / Drag & Drop Splash -->
    <div
      v-else-if="!state.previewPayload"
      style="
        flex: 1;
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        gap: 14px;
        color: var(--text-muted);
        padding: 24px;
        text-align: center;
      "
    >
      <img
        :src="logoUrl"
        alt="AssetStudioRust Logo"
        width="84"
        height="84"
        draggable="false"
        style="width: 84px; height: 84px; filter: drop-shadow(0 6px 16px rgba(0, 0, 0, 0.24))"
      >
      <div style="font-size: 20px; font-weight: 700; color: var(--text)">
        AssetStudioRust
      </div>
      <div style="max-width: 440px; line-height: 1.55">
        Drop Unity files, AssetBundles, WebFiles, APKs, folders, or <code>.asmo</code> option files anywhere onto this
        window — or select an asset from the Asset List to preview it.
      </div>
      <div style="display: flex; gap: 8px; margin-top: 4px">
        <button class="as-btn primary" @click="quickLoadFile">
          <FileUp :size="13" /> Load File...
        </button>
        <button class="as-btn" @click="quickLoadFolder">
          <FolderOpen :size="13" /> Load Folder...
        </button>
      </div>
      <div style="font-size: 11.5px; opacity: 0.8">
        <template v-if="isWeb">
          Supports Unity 1.2 – 7000.0 &amp; Tuanjie 1.0 – 1.10 · Rust Core (WebAssembly) + Nuxt 4 · 100% client-side
        </template>
        <template v-else>
          Supports Unity 1.2 – 7000.0 &amp; Tuanjie 1.0 – 1.10 · Rust Core + Electron + Nuxt 4
        </template>
      </div>
    </div>

    <!-- IMAGE (Texture2D / Texture2DArray Layer / Sprite) -->
    <template v-else-if="state.previewPayload.kind === 'Image'">
      <div class="as-toolbar" style="flex-wrap: wrap">
        <!-- R/G/B/A Channel Toggles -->
        <div style="display: inline-flex; gap: 2px">
          <button
            v-for="(ch, idx) in channelNames"
            :key="ch"
            class="as-btn"
            :class="{ active: state.textureChannels[idx] }"
            style="min-width: 26px; justify-content: center; padding: 0 6px; font-weight: 600"
            :title="`Ctrl+${ch}: Toggle ${ch} channel`"
            @click="toggleChannel(idx as 0 | 1 | 2 | 3)"
          >
            {{ ch }}
          </button>
        </div>

        <button class="as-btn" :class="{ active: showCheckerboard }" @click="showCheckerboard = !showCheckerboard">
          Grid
        </button>

        <button class="as-btn" title="Zoom out" @click="zoomOut">
          <ZoomOut :size="13" />
        </button>
        <button class="as-btn" title="Zoom in" @click="zoomIn">
          <ZoomIn :size="13" />
        </button>
        <button
          class="as-btn"
          :class="{ active: fitMode }"
          title="Fit to view"
          @click="resetFit"
        >
          <Maximize :size="12" /> Fit
        </button>
        <button class="as-btn" title="Actual size (1:1)" @click="reset1to1">
          1:1
        </button>
        <span style="font-size: 11px; color: var(--text-muted); min-width: 42px">
          {{ fitMode ? 'Fit' : `${Math.round(zoom * 100)}%` }}
        </span>

        <!-- Sprite-specific controls -->
        <template v-if="state.previewPayload.is_sprite">
          <div style="width: 1px; height: 16px; background: var(--border)" />
          <button class="as-btn" :class="{ active: state.spriteKeepOrigSize }" @click="toggleSpriteKeepOrig">
            Orig Size
          </button>
          <button class="as-btn" :class="{ active: state.spriteShowBorder }" @click="toggleSpriteBorder">
            Border
          </button>
          <select
            v-if="state.previewPayload.has_alpha_mask"
            class="as-select"
            :value="state.spriteMaskMode"
            title="Ctrl+M: Cycle Sprite Alpha Mask mode"
            @change="onMaskModeChange"
          >
            <option value="Off">
              Mask: Off
            </option>
            <option value="On">
              Mask: On
            </option>
            <option value="Preview">
              Mask: Preview
            </option>
            <option value="MaskOnly">
              Mask: Only
            </option>
          </select>
          <button
            v-if="state.previewPayload.parent_texture_asset_id !== null"
            class="as-btn"
            @click="jumpToAssets([state.previewPayload.parent_texture_asset_id!])"
          >
            Parent Texture2D
          </button>
        </template>
      </div>

      <div
        class="as-preview-stage"
        :class="{ 'as-checkerboard': showCheckerboard }"
        style="align-items: center; justify-content: center; cursor: grab"
        @wheel="onImageWheel"
        @pointerdown="onImagePointerDown"
        @pointermove="onImagePointerMove"
        @pointerup="onImagePointerUp"
        @dblclick="resetFit"
      >
        <div v-if="infoLines.length" class="as-info-overlay">
          <div v-for="(line, i) in infoLines" :key="i">
            {{ line }}
          </div>
        </div>
        <img
          :src="`data:image/png;base64,${state.previewPayload.png_base64}`"
          draggable="false"
          :style="
            fitMode
              ? {
                maxWidth: '94%',
                maxHeight: '94%',
                objectFit: 'contain',
                imageRendering: state.previewPayload.width <= 128 ? 'pixelated' : 'auto'
              }
              : {
                transform: `translate(${panX}px, ${panY}px) scale(${zoom})`,
                transformOrigin: 'center center',
                imageRendering: zoom >= 2 ? 'pixelated' : 'auto'
              }
          "
        >
      </div>
    </template>

    <!-- MESH 3D -->
    <div v-else-if="state.previewPayload.kind === 'Mesh'" class="as-preview-stage">
      <div v-if="infoLines.length" class="as-info-overlay">
        <div v-for="(line, i) in infoLines" :key="i">
          {{ line }}
        </div>
      </div>
      <MeshPreview3D :mesh="state.previewPayload.mesh" />
    </div>

    <!-- AUDIO -->
    <div v-else-if="state.previewPayload.kind === 'Audio'" class="as-preview-stage">
      <div v-if="infoLines.length" class="as-info-overlay">
        <div v-for="(line, i) in infoLines" :key="i">
          {{ line }}
        </div>
      </div>
      <AudioPreview
        :audio-base64="state.previewPayload.audio_base64"
        :mime-type="state.previewPayload.mime_type"
        :info="state.previewPayload.info"
      />
    </div>

    <!-- TEXT / SHADER / JSON -->
    <template v-else-if="state.previewPayload.kind === 'Text'">
      <div class="as-toolbar">
        <span style="font-size: 11.5px; color: var(--text-muted)">
          {{ state.previewPayload.language.toUpperCase() }} · {{ state.previewPayload.content.length.toLocaleString() }} chars
        </span>
        <select
          v-if="state.previewPayload.language === 'shaderlab'"
          class="as-select"
          :value="state.shaderTarget"
          title="SPIR-V decompilation target via Naga"
          @change="onShaderTargetChange"
        >
          <option value="glsl">
            SPIR-V → GLSL (Naga)
          </option>
          <option value="hlsl">
            SPIR-V → HLSL (Naga)
          </option>
          <option value="wgsl">
            SPIR-V → WGSL (Naga)
          </option>
          <option value="spirv">
            SPIR-V Disassembly
          </option>
        </select>
        <div style="flex: 1" />
        <label style="display: inline-flex; align-items: center; gap: 4px; font-size: 11.5px; cursor: pointer">
          <input v-model="wrapText" type="checkbox">
          Word wrap
        </label>
        <button class="as-btn" @click="copyText(state.previewPayload.content)">
          <Copy :size="12" /> Copy
        </button>
      </div>
      <div class="as-preview-stage" style="background: var(--surface)">
        <div v-if="infoLines.length" class="as-info-overlay">
          <div v-for="(line, i) in infoLines" :key="i">
            {{ line }}
          </div>
        </div>
        <pre
          class="as-code-view"
          :style="{ whiteSpace: wrapText ? 'pre-wrap' : 'pre', wordBreak: wrapText ? 'break-word' : 'normal' }"
        >{{ state.previewPayload.content }}</pre>
      </div>
    </template>

    <!-- FONT SPECIMEN -->
    <template v-else-if="state.previewPayload.kind === 'Font'">
      <div class="as-toolbar">
        <span style="font-weight: 600">{{ state.previewPayload.name }}</span>
        <span style="color: var(--text-muted)">(.{{ state.previewPayload.format }})</span>
        <input
          v-model="fontSampleText"
          class="as-input"
          style="flex: 1"
          placeholder="Type custom preview text..."
        >
      </div>
      <div
        style="
          flex: 1;
          overflow-y: auto;
          padding: 20px;
          display: flex;
          flex-direction: column;
          gap: 16px;
          background: var(--surface);
          user-select: text;
        "
        :style="{ fontFamily: fontFamilyName ? `'${fontFamilyName}', sans-serif` : 'sans-serif' }"
      >
        <div v-if="!fontFamilyName" style="color: var(--text-muted); font-family: var(--font-ui)">
          Font binary loaded (.{{ state.previewPayload.format }}), browser could not render preview glyph table.
        </div>
        <div v-for="sz in [12, 16, 22, 32, 46]" :key="sz" style="border-bottom: 1px solid var(--border-subtle); padding-bottom: 10px">
          <div style="font-size: 10.5px; font-family: var(--font-mono); color: var(--text-muted); margin-bottom: 4px">
            {{ sz }}px
          </div>
          <div :style="{ fontSize: `${sz}px`, lineHeight: 1.35 }">
            {{ fontSampleText }}
          </div>
        </div>
      </div>
    </template>

    <!-- LIVE2D CUBISM MODEL INFO -->
    <template v-else-if="state.previewPayload.kind === 'Live2D'">
      <div class="as-toolbar">
        <Sparkles :size="14" style="color: var(--accent)" />
        <span style="font-weight: 600">Live2D Cubism Model: {{ state.previewPayload.info.model_name }}</span>
        <div style="flex: 1" />
        <button class="as-btn primary" @click="runExportLive2D('selected')">
          Export Live2D Model...
        </button>
      </div>
      <div style="flex: 1; overflow-y: auto; padding: 16px; display: flex; flex-direction: column; gap: 14px; user-select: text">
        <div class="as-fieldset">
          <legend>Model Metadata</legend>
          <div><strong>SDK Version:</strong> {{ state.previewPayload.info.sdk_version }}</div>
          <div>
            <strong>Canvas:</strong> {{ state.previewPayload.info.canvas_width }} × {{ state.previewPayload.info.canvas_height }}
            (PPU: {{ state.previewPayload.info.pixel_per_unit }})
          </div>
          <div>
            <strong>Center:</strong> ({{ state.previewPayload.info.central_pos_x }}, {{ state.previewPayload.info.central_pos_y }})
          </div>
          <div v-if="state.previewPayload.info.container_path">
            <strong>Container:</strong> {{ state.previewPayload.info.container_path }}
          </div>
        </div>
        <div style="display: grid; grid-template-columns: 1fr 1fr; gap: 12px">
          <div class="as-fieldset">
            <legend>Parameters ({{ state.previewPayload.info.param_count }})</legend>
            <div style="max-height: 280px; overflow-y: auto; font-family: var(--font-mono); font-size: 11.5px">
              <div v-for="p in state.previewPayload.info.param_names" :key="p">
                {{ p }}
              </div>
            </div>
          </div>
          <div class="as-fieldset">
            <legend>Parts ({{ state.previewPayload.info.part_count }})</legend>
            <div style="max-height: 280px; overflow-y: auto; font-family: var(--font-mono); font-size: 11.5px">
              <div v-for="p in state.previewPayload.info.part_names" :key="p">
                {{ p }}
              </div>
            </div>
          </div>
        </div>
      </div>
    </template>

    <!-- NONE / UNSUPPORTED -->
    <div v-else class="as-preview-stage" style="align-items: center; justify-content: center; color: var(--text-muted)">
      <div v-if="infoLines.length" class="as-info-overlay">
        <div v-for="(line, i) in infoLines" :key="i">
          {{ line }}
        </div>
      </div>
      <div>{{ state.previewPayload.message || 'No preview available for this asset.' }}</div>
    </div>
  </div>
</template>
