<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { Check } from '@lucide/vue'
import type { ColorTheme } from '~/types/assetstudio'

const {
  state,
  appVersion,
  logoUrl,
  isWeb,
  loadPaths,
  resetSession,
  persistUiSetting,
  setColorTheme,
  toggleFilterType,
  refreshRightPaneForAsset,
  saveStudioOptions,
  saveGameOptions,
  selectAssemblyFolder,
  runExport,
  runExportXml,
  runExportAnimator,
  runExportModel,
  runExportLive2D,
  runExtract
} = useAssetStudio()

const openMenu = ref<string | null>(null)
const customVerInput = ref('')

function toggleMenu(name: string) {
  if (openMenu.value === name) {
    openMenu.value = null
  } else {
    openMenu.value = name
    if (name === 'options') {
      customVerInput.value = state.gameOptions.custom_unity_version || ''
    }
  }
}

function closeMenus() {
  openMenu.value = null
}

function onDocClick(e: MouseEvent) {
  const target = e.target as HTMLElement | null
  if (!target?.closest('.as-menubar')) {
    closeMenus()
  }
}

onMounted(() => document.addEventListener('mousedown', onDocClick))
onBeforeUnmount(() => document.removeEventListener('mousedown', onDocClick))

async function onLoadFile() {
  closeMenus()
  const files = await window.assetStudio.openFiles({ title: 'Load Unity file(s) / AssetBundle(s)' })
  if (files.length) await loadPaths(files)
}

async function onLoadFolder() {
  closeMenus()
  const folder = await window.assetStudio.openFolder('Load folder')
  if (folder) await loadPaths([folder])
}

async function onToggleStudioOption(key: 'display_all' | 'parse_by_typetree' | 'decompress_to_disk' | 'build_tree_structure') {
  const next = { ...state.studioOptions, [key]: !state.studioOptions[key] }
  await saveStudioOptions(next)
}

function onToggleUi(key: 'enablePreview' | 'displayInfo' | 'autoplayAudio' | 'useDumpTreeView' | 'showConsole' | 'showDebugLogs') {
  state[key] = !state[key]
  if (key !== 'showDebugLogs') {
    void persistUiSetting(key, state[key])
  }
  if ((key === 'enablePreview' || key === 'useDumpTreeView') && state.lastSelectedAssetId !== null) {
    void refreshRightPaneForAsset(state.lastSelectedAssetId)
  }
}

async function onApplyInlineUnityVersion() {
  try {
    await saveGameOptions({
      ...state.gameOptions,
      custom_unity_version: customVerInput.value.trim() || null
    })
    state.statusText = state.gameOptions.custom_unity_version
      ? `Custom Unity version set to ${state.gameOptions.custom_unity_version}`
      : 'Custom Unity version cleared.'
    closeMenus()
  } catch (e) {
    state.statusText = `Invalid Unity version: ${e}`
  }
}

async function onSaveAsmo() {
  closeMenus()
  const ver = state.gameOptions.custom_unity_version ? `_${state.gameOptions.custom_unity_version}` : ''
  const path = await window.assetStudio.saveFile({
    title: 'Save Game Options (.asmo)',
    defaultPath: `GameOptions${ver}.asmo`,
    filters: [{ name: 'AssetStudioMod Options', extensions: ['asmo'] }]
  })
  if (!path) return
  try {
    await window.assetStudio.saveAsmoFile(path)
    state.statusText = `Saved game options to ${path}`
  } catch (e) {
    state.statusText = `Save .asmo failed: ${e}`
  }
}

async function onLoadAsmo() {
  closeMenus()
  const files = await window.assetStudio.openFiles({
    title: 'Load Game Options (.asmo)',
    filters: [{ name: 'AssetStudioMod Options', extensions: ['asmo'] }],
    multi: false
  })
  const file = files[0]
  if (!file) return
  try {
    state.gameOptions = await window.assetStudio.loadAsmoFile(file)
    state.statusText = `Loaded game options from ${file}`
  } catch (e) {
    state.statusText = `Load .asmo failed: ${e}`
  }
}

async function onExportClasses() {
  closeMenus()
  const dir = await window.assetStudio.openFolder('Select folder to export class structures', 'export')
  if (!dir) return
  try {
    const count = await window.assetStudio.exportClassStructures(dir)
    state.statusText = isWeb.value
      ? `Exported ${count} class structure(s) (download started)`
      : `Exported ${count} class structure(s) to ${dir}`
  } catch (e) {
    state.statusText = `Export class structures failed: ${e}`
  }
}

function isTypeChecked(t: string): boolean {
  return state.selectedTypes.includes(t)
}

function onQuit() {
  void window.assetStudio.quit()
}
</script>

<template>
  <header class="as-menubar">
    <!-- BRAND LOGO -->
    <button
      class="as-menu-btn as-brand-btn"
      :title="`About AssetStudioRust v${appVersion}`"
      @click="closeMenus(); state.openDialog = 'about'"
    >
      <img
        :src="logoUrl"
        alt="AssetStudioRust"
        class="as-brand-logo"
        width="18"
        height="18"
        draggable="false"
      >
    </button>

    <!-- FILE -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'file' }" @click="toggleMenu('file')">
        File
      </button>
      <div v-if="openMenu === 'file'" class="as-dropdown">
        <button class="as-menu-item" @click="onLoadFile">
          Load file...
        </button>
        <button class="as-menu-item" @click="onLoadFolder">
          Load folder...
        </button>
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeMenus(); runExtract(false)">
          Extract file...
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExtract(true)">
          Extract folder...
        </button>
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeMenus(); resetSession()">
          Clear
        </button>
        <button v-if="!isWeb" class="as-menu-item" @click="onQuit">
          Exit
        </button>
      </div>
    </div>

    <!-- OPTIONS -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'options' }" @click="toggleMenu('options')">
        Options
      </button>
      <div v-if="openMenu === 'options'" class="as-dropdown" style="min-width: 280px">
        <button class="as-menu-item" @click="onToggleStudioOption('display_all')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.studioOptions.display_all" :size="13" /></span>
            Display all assets
          </span>
        </button>
        <button class="as-menu-item" @click="onToggleStudioOption('parse_by_typetree')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.studioOptions.parse_by_typetree" :size="13" /></span>
            Parse assets using their typetree
          </span>
        </button>
        <button v-if="!isWeb" class="as-menu-item" @click="onToggleStudioOption('decompress_to_disk')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.studioOptions.decompress_to_disk" :size="13" /></span>
            Decompress bundles to disk
          </span>
        </button>
        <button class="as-menu-item" @click="onToggleStudioOption('build_tree_structure')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.studioOptions.build_tree_structure" :size="13" /></span>
            Build scene hierarchy
          </span>
        </button>
        <button class="as-menu-item" @click="closeMenus(); state.openDialog = 'studio'">
          <span class="as-menu-item-left"><span class="as-menu-check" />More options... (Studio)</span>
        </button>

        <div class="as-menu-sep" />

        <button class="as-menu-item" @click="onToggleUi('enablePreview')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.enablePreview" :size="13" /></span>
            Enable preview
          </span>
        </button>
        <button class="as-menu-item" @click="onToggleUi('displayInfo')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.displayInfo" :size="13" /></span>
            Display asset information
          </span>
        </button>
        <button class="as-menu-item" @click="onToggleUi('autoplayAudio')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.autoplayAudio" :size="13" /></span>
            Autoplay audio assets
          </span>
        </button>
        <button class="as-menu-item" @click="onToggleUi('useDumpTreeView')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.useDumpTreeView" :size="13" /></span>
            Use tree view to display dump
          </span>
        </button>

        <div class="as-menu-sep" />
        <div class="as-menu-header">
          Custom Unity Version
        </div>
        <div class="as-menu-inline-input">
          <input
            v-model="customVerInput"
            placeholder="e.g. 2022.3.2f1"
            @keydown.enter="onApplyInlineUnityVersion"
          >
          <button class="as-btn primary" @click="onApplyInlineUnityVersion">
            Set
          </button>
        </div>
        <button class="as-menu-item" @click="closeMenus(); state.openDialog = 'game'">
          <span class="as-menu-item-left"><span class="as-menu-check" />Game-specific options...</span>
        </button>
        <button class="as-menu-item" @click="onLoadAsmo">
          <span class="as-menu-item-left"><span class="as-menu-check" />Load .asmo options...</span>
        </button>
        <button class="as-menu-item" @click="onSaveAsmo">
          <span class="as-menu-item-left"><span class="as-menu-check" />Save current options (.asmo)...</span>
        </button>

        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeMenus(); selectAssemblyFolder()">
          <span class="as-menu-item-left"><span class="as-menu-check" />Select Assembly Folder (Managed/DummyDll)...</span>
        </button>
        <button class="as-menu-item" @click="closeMenus(); state.openDialog = 'export'">
          <span class="as-menu-item-left"><span class="as-menu-check" />Export options...</span>
        </button>
      </div>
    </div>

    <!-- MODEL -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'model' }" @click="toggleMenu('model')">
        Model
      </button>
      <div v-if="openMenu === 'model'" class="as-dropdown" style="min-width: 310px">
        <button class="as-menu-item" @click="closeMenus(); runExportModel('allSplit', false)">
          Export all objects (split)
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportModel('selectedSplit', false)">
          Export selected objects (split)
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportModel('selectedSplitAnims', false)">
          Export selected objects (split) + selected AnimationClips
        </button>
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeMenus(); runExportModel('selectedMerge', false)">
          Export selected objects (merge)
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportModel('selectedMergeAnims', false)">
          Export selected objects (merge) + selected AnimationClips
        </button>
        <div class="as-menu-sep" />
        <div class="as-menu-header">
          glTF Binary (.glb)
        </div>
        <button class="as-menu-item" @click="closeMenus(); runExportModel('selectedSplit', true)">
          Export selected objects as GLB (split)
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportModel('selectedMerge', true)">
          Export selected objects as GLB (merge)
        </button>
      </div>
    </div>

    <!-- EXPORT -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'export' }" @click="toggleMenu('export')">
        Export
      </button>
      <div v-if="openMenu === 'export'" class="as-dropdown" style="min-width: 270px">
        <button class="as-menu-item" @click="closeMenus(); runExport('all', 'convert')">
          All assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('selected', 'convert')">
          Selected assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('filtered', 'convert')">
          Filtered assets
        </button>
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeMenus(); runExportAnimator(false)">
          Animator + selected AnimationClips (FBX)
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportAnimator(true)">
          Animator + selected AnimationClips (GLB)
        </button>
        <div class="as-menu-sep" />
        <div class="as-menu-header">
          Raw (.dat)
        </div>
        <button class="as-menu-item" @click="closeMenus(); runExport('all', 'raw')">
          Raw: All assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('selected', 'raw')">
          Raw: Selected assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('filtered', 'raw')">
          Raw: Filtered assets
        </button>
        <div class="as-menu-sep" />
        <div class="as-menu-header">
          Dump (.txt / .json)
        </div>
        <button class="as-menu-item" @click="closeMenus(); runExport('selected', 'dump')">
          Dump (.txt): Selected assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('filtered', 'dump')">
          Dump (.txt): Filtered assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('selected', 'jsondump')">
          JSON Dump (.json): Selected assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExport('filtered', 'jsondump')">
          JSON Dump (.json): Filtered assets
        </button>
        <div class="as-menu-sep" />
        <div class="as-menu-header">
          Live2D Cubism Models
        </div>
        <button class="as-menu-item" :disabled="!state.overview.has_live2d_models" @click="closeMenus(); runExportLive2D('all')">
          Live2D: All models
        </button>
        <button class="as-menu-item" :disabled="!state.overview.has_live2d_models" @click="closeMenus(); runExportLive2D('selected')">
          Live2D: Selected models
        </button>
        <button class="as-menu-item" :disabled="!state.overview.has_live2d_models" @click="closeMenus(); runExportLive2D('selectedWithClips')">
          Live2D: Model + selected AnimationClips
        </button>
        <div class="as-menu-sep" />
        <div class="as-menu-header">
          Asset List XML
        </div>
        <button class="as-menu-item" @click="closeMenus(); runExportXml('all')">
          XML: All assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportXml('selected')">
          XML: Selected assets
        </button>
        <button class="as-menu-item" @click="closeMenus(); runExportXml('filtered')">
          XML: Filtered assets
        </button>
      </div>
    </div>

    <!-- FILTER TYPE -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'filter' }" @click="toggleMenu('filter')">
        Filter Type
        <span v-if="!isTypeChecked('All')" style="font-size: 10px; color: var(--accent); font-weight: 700">
          ({{ state.selectedTypes.length }})
        </span>
      </button>
      <div v-if="openMenu === 'filter'" class="as-dropdown">
        <button class="as-menu-item" @click="toggleFilterType('All')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="isTypeChecked('All')" :size="13" /></span>
            All
          </span>
        </button>
        <div v-if="state.overview.available_types.length" class="as-menu-sep" />
        <button
          v-for="t in state.overview.available_types"
          :key="t"
          class="as-menu-item"
          @click="toggleFilterType(t)"
        >
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="isTypeChecked(t)" :size="13" /></span>
            {{ t }}
          </span>
        </button>
      </div>
    </div>

    <!-- DEBUG -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'debug' }" @click="toggleMenu('debug')">
        Debug
      </button>
      <div v-if="openMenu === 'debug'" class="as-dropdown">
        <button class="as-menu-item" @click="onToggleUi('showConsole')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.showConsole" :size="13" /></span>
            Show console logger
          </span>
        </button>
        <button class="as-menu-item" @click="onToggleUi('showDebugLogs')">
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.showDebugLogs" :size="13" /></span>
            Show debug messages
          </span>
        </button>
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="onExportClasses">
          <span class="as-menu-item-left"><span class="as-menu-check" />Export class structures...</span>
        </button>
      </div>
    </div>

    <!-- ABOUT -->
    <button class="as-menu-btn" @click="closeMenus(); state.openDialog = 'about'">
      About
    </button>

    <div class="as-menu-spacer" />

    <a
      v-if="isWeb"
      href="https://github.com/StarHeartHunt/AssetStudioRust"
      target="_blank"
      rel="noopener noreferrer"
      class="as-menu-btn"
      style="text-decoration: none; font-size: 11px; opacity: 0.85"
      title="Running 100% locally in WebAssembly · View source & desktop releases on GitHub"
    >
      WASM · GitHub
    </a>

    <!-- COLOR THEME (right-aligned matching AssetStudioMod) -->
    <div class="as-menu-trigger">
      <button class="as-menu-btn" :class="{ open: openMenu === 'theme' }" @click="toggleMenu('theme')">
        Theme: {{ state.colorTheme }}
      </button>
      <div v-if="openMenu === 'theme'" class="as-dropdown right" style="min-width: 170px">
        <button
          v-for="th in (['system', 'light', 'dark'] as ColorTheme[])"
          :key="th"
          class="as-menu-item"
          @click="setColorTheme(th); closeMenus()"
        >
          <span class="as-menu-item-left">
            <span class="as-menu-check"><Check v-if="state.colorTheme === th" :size="13" /></span>
            {{ th === 'system' ? 'Use system setting' : th.charAt(0).toUpperCase() + th.slice(1) }}
          </span>
        </button>
      </div>
    </div>
  </header>
</template>
