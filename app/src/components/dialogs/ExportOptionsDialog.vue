<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { X } from '@lucide/vue'
import type { ExportOptions } from '~/types/assetstudio'

const { state, isWeb, saveExportOptions } = useAssetStudio()

const activeTab = ref<'general' | 'images' | 'fbx' | 'live2d'>('general')
const draft = ref<ExportOptions | null>(null)

onMounted(async () => {
  const src = state.exportOptions ?? (await window.assetStudio.getExportOptions())
  const copy: ExportOptions = JSON.parse(JSON.stringify(src))
  // Normalize any legacy persisted FBX version index to the genuinely implemented 7.4 (3) or 7.5 (4) formats
  copy.fbx_settings.fbx_version_index = copy.fbx_settings.fbx_version_index >= 4 ? 4 : 3
  draft.value = copy
})

async function onApply() {
  if (!draft.value) return
  await saveExportOptions(draft.value)
  state.statusText = 'Export options saved.'
  state.openDialog = null
}

const fbxVersions = [
  { value: 3, label: 'FBX 2014 / 2015 (7.4 — 32-bit binary)' },
  { value: 4, label: 'FBX 2016 – 2020 (7.5 — 64-bit binary)' }
]
</script>

<template>
  <div class="as-modal-backdrop" @mousedown.self="state.openDialog = null">
    <div class="as-modal" style="width: 600px">
      <div class="as-modal-header">
        <span>Export Options</span>
        <button class="as-btn" style="padding: 0 6px" @click="state.openDialog = null">
          <X :size="14" />
        </button>
      </div>

      <div class="as-tabs">
        <button class="as-tab" :class="{ active: activeTab === 'general' }" @click="activeTab = 'general'">
          General
        </button>
        <button class="as-tab" :class="{ active: activeTab === 'images' }" @click="activeTab = 'images'">
          Images
        </button>
        <button class="as-tab" :class="{ active: activeTab === 'fbx' }" @click="activeTab = 'fbx'">
          FBX / 3D
        </button>
        <button class="as-tab" :class="{ active: activeTab === 'live2d' }" @click="activeTab = 'live2d'">
          Cubism (Live2D)
        </button>
      </div>

      <div v-if="draft" class="as-modal-body">
        <!-- GENERAL TAB -->
        <template v-if="activeTab === 'general'">
          <fieldset class="as-fieldset">
            <legend>Grouping &amp; File Naming</legend>
            <div class="as-row">
              <span style="width: 140px">Group exported assets by:</span>
              <select v-model="draft.asset_group_option" class="as-select" style="flex: 1">
                <option value="TypeName">
                  Type name
                </option>
                <option value="ContainerPath">
                  Container path
                </option>
                <option value="ContainerPathFull">
                  Container path (full)
                </option>
                <option value="SourceFileName">
                  Source file name
                </option>
                <option value="SceneHierarchy">
                  Scene hierarchy
                </option>
                <option value="DoNotGroup">
                  Do not group
                </option>
              </select>
            </div>
            <div class="as-row">
              <span style="width: 140px">Filename format:</span>
              <select v-model="draft.filename_format" class="as-select" style="flex: 1">
                <option value="AssetName">
                  assetName
                </option>
                <option value="AssetNamePathId">
                  assetName @PathID
                </option>
                <option value="PathId">
                  PathID
                </option>
                <option value="AssetNameHash">
                  assetName #Hash
                </option>
              </select>
            </div>
          </fieldset>

          <fieldset class="as-fieldset">
            <legend>Behavior</legend>
            <div class="as-row">
              <label><input v-model="draft.restore_extension_name" type="checkbox"> Restore extension name from Container path</label>
            </div>
            <div class="as-row">
              <label><input v-model="draft.overwrite_existing_files" type="checkbox"> Overwrite existing files</label>
            </div>
            <div v-if="!isWeb" class="as-row">
              <label><input v-model="draft.open_after_export" type="checkbox"> Open output folder after export</label>
            </div>
            <div class="as-row">
              <label><input v-model="draft.convert_audio" type="checkbox"> Convert AudioClip (FSB5 / Ogg / MP3) to WAV</label>
            </div>
            <div class="as-row">
              <label><input v-model="draft.raw_byte_array_from_mono" type="checkbox"> Extract raw byte arrays from MonoBehaviour</label>
            </div>
            <div v-if="!isWeb" class="as-row">
              <label><input v-model="draft.parallel_export" type="checkbox"> Enable parallel export (Rayon workers):</label>
              <input
                v-model.number="draft.parallel_export_count"
                type="number"
                min="1"
                max="32"
                class="as-input"
                style="width: 68px"
                :disabled="!draft.parallel_export"
              >
            </div>
          </fieldset>
        </template>

        <!-- IMAGES TAB -->
        <template v-else-if="activeTab === 'images'">
          <fieldset class="as-fieldset">
            <legend>Texture2D &amp; Sprite Export</legend>
            <div class="as-row">
              <label><input v-model="draft.convert_texture" type="checkbox"> Convert textures to image format</label>
            </div>
            <div class="as-row">
              <span style="width: 140px">Image format:</span>
              <select
                v-model="draft.image_format"
                class="as-select"
                style="flex: 1"
                :disabled="!draft.convert_texture"
              >
                <option value="Png">
                  PNG (.png)
                </option>
                <option value="Webp">
                  WebP (.webp)
                </option>
                <option value="Tga">
                  TGA (.tga)
                </option>
                <option value="Bmp">
                  BMP (.bmp)
                </option>
                <option value="Jpeg">
                  JPEG (.jpg)
                </option>
              </select>
            </div>
            <div class="as-row">
              <label><input v-model="draft.export_sprite_with_mask" type="checkbox"> Export Sprites with alpha mask applied</label>
            </div>
            <div class="as-row">
              <label><input v-model="draft.keep_sprite_size" type="checkbox"> Keep original padded Sprite canvas size</label>
            </div>
          </fieldset>
        </template>

        <!-- FBX TAB -->
        <template v-else-if="activeTab === 'fbx'">
          <fieldset class="as-fieldset">
            <legend>FBX Format &amp; Scale</legend>
            <div class="as-row">
              <span style="width: 120px">Scale factor:</span>
              <input
                v-model.number="draft.fbx_settings.scale_factor"
                type="number"
                step="0.1"
                class="as-input"
                style="width: 90px"
              >
              <span style="width: 90px; margin-left: 12px">Bone size:</span>
              <input
                v-model.number="draft.fbx_settings.bone_size"
                type="number"
                min="1"
                max="100"
                class="as-input"
                style="width: 90px"
              >
            </div>
            <div class="as-row">
              <span style="width: 120px">FBX format:</span>
              <select v-model.number="draft.fbx_settings.fbx_format" class="as-select" style="flex: 1">
                <option :value="0">
                  Binary
                </option>
                <option :value="1">
                  ASCII
                </option>
              </select>
            </div>
            <div class="as-row">
              <span style="width: 120px">FBX version:</span>
              <select v-model.number="draft.fbx_settings.fbx_version_index" class="as-select" style="flex: 1">
                <option v-for="v in fbxVersions" :key="v.value" :value="v.value">
                  {{ v.label }}
                </option>
              </select>
            </div>
          </fieldset>

          <fieldset class="as-fieldset">
            <legend>Geometry, Rigging &amp; Animation</legend>
            <div style="display: grid; grid-template-columns: 1fr 1fr; gap: 8px">
              <label class="as-row"><input v-model="draft.fbx_settings.export_all_nodes" type="checkbox"> Export all nodes</label>
              <label class="as-row"><input v-model="draft.fbx_settings.export_skins" type="checkbox"> Export skins</label>
              <label class="as-row"><input v-model="draft.fbx_settings.export_animations" type="checkbox"> Export animations</label>
              <label class="as-row"><input v-model="draft.fbx_settings.export_blend_shape" type="checkbox"> Export blend shapes</label>
              <label class="as-row"><input v-model="draft.fbx_settings.cast_to_bone" type="checkbox"> Cast nodes to bone</label>
              <label class="as-row"><input v-model="draft.fbx_settings.dump_materials" type="checkbox"> Dump material JSON</label>
              <label class="as-row">
                <input v-model="draft.fbx_settings.export_all_uvs_as_diffuse_maps" type="checkbox"> All UVs as diffuse maps
              </label>
            </div>
            <div class="as-row" style="margin-top: 4px">
              <label><input v-model="draft.fbx_settings.euler_filter" type="checkbox"> Euler filter (gimbal unroll), precision:</label>
              <input
                v-model.number="draft.fbx_settings.filter_precision"
                type="number"
                step="0.05"
                class="as-input"
                style="width: 80px"
                :disabled="!draft.fbx_settings.euler_filter"
              >
            </div>
          </fieldset>
        </template>

        <!-- LIVE2D TAB -->
        <template v-else-if="activeTab === 'live2d'">
          <fieldset class="as-fieldset">
            <legend>Live2D Cubism Export (SDK 3.0 – 5.3)</legend>
            <div class="as-row">
              <span style="width: 140px">Group models by:</span>
              <select v-model="draft.live2d_options.model_group_option" class="as-select" style="flex: 1">
                <option value="ContainerPath">
                  Container path
                </option>
                <option value="SourceFileName">
                  Source file name
                </option>
                <option value="ModelName">
                  Model name
                </option>
              </select>
            </div>
            <div class="as-row">
              <span style="width: 140px">Motion export mode:</span>
              <select v-model="draft.live2d_options.motion_mode" class="as-select" style="flex: 1">
                <option value="MonoBehaviour">
                  CubismFadeMotionData (MonoBehaviour)
                </option>
                <option value="AnimationClipV2">
                  AnimationClip (V2)
                </option>
              </select>
            </div>
            <div class="as-row">
              <label><input v-model="draft.live2d_options.force_bezier" type="checkbox"> Force Bezier curves in .motion3.json</label>
            </div>
            <div class="as-row">
              <label><input v-model="draft.live2d_options.search_by_filename" type="checkbox"> Match related textures &amp; physics by filename</label>
            </div>
            <div class="as-row">
              <label><input v-model="draft.live2d_options.filter_textures" type="checkbox"> Filter unrelated textures</label>
            </div>
          </fieldset>
        </template>
      </div>

      <div class="as-modal-footer">
        <button class="as-btn" @click="state.openDialog = null">
          Cancel
        </button>
        <button class="as-btn primary" @click="onApply">
          OK
        </button>
      </div>
    </div>
  </div>
</template>
