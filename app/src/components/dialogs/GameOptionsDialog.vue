<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { X } from '@lucide/vue'
import type { GameOptions } from '~/types/assetstudio'

const { state, saveGameOptions } = useAssetStudio()

const draft = ref<GameOptions>({ ...state.gameOptions })
const versionInput = ref(state.gameOptions.custom_unity_version || '')
const errorMsg = ref<string | null>(null)

onMounted(() => {
  draft.value = { ...state.gameOptions }
  versionInput.value = state.gameOptions.custom_unity_version || ''
})

const presets = [
  { label: 'Unity 1.2', ver: '1.2.2f1' },
  { label: 'Unity 1.6', ver: '1.6.0f1' },
  { label: 'Unity 2.0', ver: '2.0.0f1' },
  { label: 'Unity 2.5', ver: '2.5.0f1' },
  { label: 'Unity 2.6', ver: '2.6.0f1' },
  { label: 'Unity 3.5', ver: '3.5.7f6' },
  { label: 'Unity 4.7', ver: '4.7.2f1' },
  { label: 'Unity 5.6', ver: '5.6.7f1' },
  { label: '2019.4 LTS', ver: '2019.4.40f1' },
  { label: '2022.3 LTS', ver: '2022.3.20f1' },
  { label: 'Unity 6', ver: '6000.0.25f1' },
  { label: 'Tuanjie 1.3', ver: '2022.3.2t13' }
]

const compressionModes = ['Auto', 'None', 'Lzma', 'Lz4', 'Lz4HC', 'Lzham', 'Zstd', 'Oodle']

async function onLoadAsmo() {
  const files = await window.assetStudio.openFiles({
    title: 'Load Game Options (.asmo)',
    filters: [{ name: 'AssetStudioMod Options', extensions: ['asmo'] }],
    multi: false
  })
  const file = files[0]
  if (!file) return
  try {
    const loaded = await window.assetStudio.loadAsmoFile(file)
    state.gameOptions = loaded
    draft.value = { ...loaded }
    versionInput.value = loaded.custom_unity_version || ''
    errorMsg.value = null
    state.statusText = `Loaded .asmo options from ${file}`
  } catch (e) {
    errorMsg.value = String(e)
  }
}

async function onSaveAsmo() {
  try {
    await saveGameOptions({
      ...draft.value,
      custom_unity_version: versionInput.value.trim() || null
    })
    const ver = state.gameOptions.custom_unity_version ? `_${state.gameOptions.custom_unity_version}` : ''
    const out = await window.assetStudio.saveFile({
      title: 'Save Game Options (.asmo)',
      defaultPath: `GameOptions${ver}.asmo`,
      filters: [{ name: 'AssetStudioMod Options', extensions: ['asmo'] }]
    })
    if (!out) return
    await window.assetStudio.saveAsmoFile(out)
    state.statusText = `Saved .asmo options to ${out}`
  } catch (e) {
    errorMsg.value = String(e)
  }
}

function resetDefaults() {
  versionInput.value = ''
  draft.value = {
    custom_unity_version: null,
    custom_block_info_compression: 'Auto',
    custom_block_compression: 'Auto',
    tuanjie_mesh_parsing_mode: 'Auto'
  }
  errorMsg.value = null
}

async function onApply() {
  errorMsg.value = null
  try {
    await saveGameOptions({
      ...draft.value,
      custom_unity_version: versionInput.value.trim() || null
    })
    state.statusText = state.gameOptions.custom_unity_version
      ? `Game options applied (Unity ${state.gameOptions.custom_unity_version}).`
      : 'Game options applied.'
    state.openDialog = null
  } catch (e) {
    errorMsg.value = String(e)
  }
}
</script>

<template>
  <div class="as-modal-backdrop" @mousedown.self="state.openDialog = null">
    <div class="as-modal" style="width: 580px">
      <div class="as-modal-header">
        <span>Game-Specific Options (.asmo)</span>
        <button class="as-btn" style="padding: 0 6px" @click="state.openDialog = null">
          <X :size="14" />
        </button>
      </div>

      <div class="as-modal-body">
        <fieldset class="as-fieldset">
          <legend>Custom Unity Version Override</legend>
          <div class="as-row">
            <input
              v-model="versionInput"
              class="as-input"
              style="flex: 1"
              placeholder="Auto-detect from file header (e.g. 2022.3.20f1, 6000.0.25f1, 2022.3.2t13)"
            >
            <button class="as-btn" @click="versionInput = ''">
              Clear
            </button>
          </div>
          <div style="display: flex; flex-wrap: wrap; gap: 4px; margin-top: 2px">
            <button
              v-for="p in presets"
              :key="p.ver"
              class="as-btn"
              style="height: 21px; padding: 0 7px; font-size: 11px"
              :class="{ active: versionInput === p.ver }"
              @click="versionInput = p.ver"
            >
              {{ p.label }}
            </button>
          </div>
        </fieldset>

        <fieldset class="as-fieldset">
          <legend>AssetBundle Compression Overrides</legend>
          <div class="as-row">
            <span style="width: 175px">BlockInfo compression:</span>
            <select v-model="draft.custom_block_info_compression" class="as-select" style="flex: 1">
              <option v-for="m in compressionModes" :key="m" :value="m">
                {{ m }}
              </option>
            </select>
          </div>
          <div class="as-row">
            <span style="width: 175px">Block data compression:</span>
            <select v-model="draft.custom_block_compression" class="as-select" style="flex: 1">
              <option v-for="m in compressionModes" :key="m" :value="m">
                {{ m }}
              </option>
            </select>
          </div>
        </fieldset>

        <fieldset class="as-fieldset">
          <legend>Tuanjie Engine</legend>
          <div class="as-row">
            <span style="width: 175px">Mesh parsing mode:</span>
            <select v-model="draft.tuanjie_mesh_parsing_mode" class="as-select" style="flex: 1">
              <option value="Auto">
                Auto (detect from Unity version / BuildType)
              </option>
              <option value="Tuanjie">
                Force Tuanjie Mesh layout
              </option>
              <option value="Unity">
                Force standard Unity Mesh layout
              </option>
            </select>
          </div>
        </fieldset>

        <div v-if="errorMsg" style="color: #dc2626; font-size: 12px">
          {{ errorMsg }}
        </div>
      </div>

      <div class="as-modal-footer" style="justify-content: space-between">
        <div style="display: flex; gap: 6px">
          <button class="as-btn" @click="onLoadAsmo">
            Load .asmo...
          </button>
          <button class="as-btn" @click="onSaveAsmo">
            Save .asmo...
          </button>
          <button class="as-btn" @click="resetDefaults">
            Reset
          </button>
        </div>
        <div style="display: flex; gap: 6px">
          <button class="as-btn" @click="state.openDialog = null">
            Cancel
          </button>
          <button class="as-btn primary" @click="onApply">
            Apply
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
