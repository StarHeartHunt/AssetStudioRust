<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from 'vue'
import type { SpriteMaskMode } from '~/types/assetstudio'

const {
  state,
  init,
  loadPaths,
  loadPreview,
  switchRightTab,
  saveGameOptions
} = useAssetStudio()

// Resizable split pane
const leftWidth = ref(540)
const draggingSplit = ref(false)

// Drag & drop overlay state
const isDragOver = ref(false)
let dragCounter = 0

function onSplitMouseDown(e: MouseEvent) {
  e.preventDefault()
  draggingSplit.value = true
  const startX = e.clientX
  const startW = leftWidth.value

  const onMove = (ev: MouseEvent) => {
    const maxW = Math.max(260, window.innerWidth - 380)
    leftWidth.value = Math.max(240, Math.min(maxW, startW + (ev.clientX - startX)))
  }
  const onUp = () => {
    draggingSplit.value = false
    window.removeEventListener('mousemove', onMove)
    window.removeEventListener('mouseup', onUp)
  }
  window.addEventListener('mousemove', onMove)
  window.addEventListener('mouseup', onUp)
}

// Drag & Drop files / folders / .asmo onto window
function onDragEnter(e: DragEvent) {
  e.preventDefault()
  dragCounter++
  isDragOver.value = true
}

function onDragOver(e: DragEvent) {
  e.preventDefault()
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
}

function onDragLeave(e: DragEvent) {
  e.preventDefault()
  dragCounter = Math.max(0, dragCounter - 1)
  if (dragCounter === 0) isDragOver.value = false
}

async function onDrop(e: DragEvent) {
  e.preventDefault()
  dragCounter = 0
  isDragOver.value = false
  if (!e.dataTransfer) return

  if (window.assetStudio.registerDroppedTransfer) {
    const paths = await window.assetStudio.registerDroppedTransfer(e.dataTransfer)
    if (paths.length > 0) {
      await loadPaths(paths)
    }
    return
  }

  const files = e.dataTransfer.files
  if (!files || files.length === 0) return

  const paths: string[] = []
  for (let i = 0; i < files.length; i++) {
    const file = files[i]
    if (!file) continue
    try {
      const p = window.assetStudio.getPathForFile(file)
      if (p) paths.push(p)
    } catch {
      // ignore non-file drops
    }
  }
  if (paths.length > 0) {
    await loadPaths(paths)
  }
}

// Global AssetStudio / AssetStudioMod preview hotkeys
function onKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape' && state.openDialog) {
    state.openDialog = null
    return
  }

  const target = e.target as HTMLElement | null
  if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable)) {
    return
  }

  if (!e.ctrlKey && !e.metaKey) return
  const key = e.key.toLowerCase()

  // Image / Sprite RGBA channel hotkeys: Ctrl+R, Ctrl+G, Ctrl+B, Ctrl+A
  if (state.previewPayload?.kind === 'Image') {
    const chMap: Record<string, 0 | 1 | 2 | 3> = { r: 0, g: 1, b: 2, a: 3 }
    const idx = chMap[key]
    if (idx !== undefined) {
      e.preventDefault()
      const next = [...state.textureChannels] as [boolean, boolean, boolean, boolean]
      next[idx] = !next[idx]
      state.textureChannels = next
      if (state.lastSelectedAssetId !== null) void loadPreview(state.lastSelectedAssetId)
      return
    }
    if (key === 'm' && state.previewPayload.is_sprite && state.previewPayload.has_alpha_mask) {
      e.preventDefault()
      const order: SpriteMaskMode[] = ['Off', 'On', 'Preview', 'MaskOnly']
      const curIdx = order.indexOf(state.spriteMaskMode)
      state.spriteMaskMode = order[(curIdx + 1) % order.length] ?? 'Off'
      if (state.lastSelectedAssetId !== null) void loadPreview(state.lastSelectedAssetId)
      return
    }
  }

  // 3D Mesh hotkeys: Ctrl+W (wireframe), Ctrl+S (shade/vertex color), Ctrl+N (normals)
  if (state.previewPayload?.kind === 'Mesh') {
    if (key === 'w') {
      e.preventDefault()
      state.meshWireframeMode = ((state.meshWireframeMode + 1) % 3) as 0 | 1 | 2
    } else if (key === 's') {
      e.preventDefault()
      state.meshShadeMode = (state.meshShadeMode === 0 ? 1 : 0) as 0 | 1
    } else if (key === 'n') {
      e.preventDefault()
      state.meshNormalMode = (state.meshNormalMode === 0 ? 1 : 0) as 0 | 1
    }
  }
}

async function clearCustomUnityVersion() {
  if (!state.gameOptions.custom_unity_version) return
  await saveGameOptions({ ...state.gameOptions, custom_unity_version: null })
  state.statusText = 'Cleared custom Unity version override.'
}

onMounted(() => {
  void init()
  window.addEventListener('keydown', onKeyDown)
  window.addEventListener('dragenter', onDragEnter)
  window.addEventListener('dragover', onDragOver)
  window.addEventListener('dragleave', onDragLeave)
  window.addEventListener('drop', onDrop)
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown)
  window.removeEventListener('dragenter', onDragEnter)
  window.removeEventListener('dragover', onDragOver)
  window.removeEventListener('dragleave', onDragLeave)
  window.removeEventListener('drop', onDrop)
})
</script>

<template>
  <div class="as-shell">
    <!-- Top Menu Bar -->
    <MenuBar />

    <!-- Main Split Pane -->
    <main class="as-main">
      <!-- LEFT PANE -->
      <section class="as-left-pane" :style="{ width: `${leftWidth}px` }">
        <div class="as-tabs">
          <button
            class="as-tab"
            :class="{ active: state.leftTab === 'scene' }"
            @click="state.leftTab = 'scene'"
          >
            Scene Hierarchy
          </button>
          <button
            class="as-tab"
            :class="{ active: state.leftTab === 'assets' }"
            @click="state.leftTab = 'assets'"
          >
            Asset List
            <span v-if="state.overview.asset_count > 0" style="font-size: 10.5px; opacity: 0.75">
              ({{ state.visibleAssetIds.length }}/{{ state.overview.asset_count }})
            </span>
          </button>
          <button
            class="as-tab"
            :class="{ active: state.leftTab === 'classes' }"
            @click="state.leftTab = 'classes'"
          >
            Asset Classes
            <span v-if="state.classStructures.length > 0" style="font-size: 10.5px; opacity: 0.75">
              ({{ state.classStructures.length }})
            </span>
          </button>
        </div>

        <SceneHierarchy v-if="state.leftTab === 'scene'" />
        <AssetList v-else-if="state.leftTab === 'assets'" />
        <AssetClasses v-else />

        <!-- Bottom Left Progress Bar -->
        <div class="as-progress-bar-wrap">
          <div class="as-progress-track">
            <div v-if="state.busy" class="as-progress-fill indeterminate" />
            <div v-if="state.progressLabel" class="as-progress-label">
              {{ state.progressLabel }}
            </div>
          </div>
        </div>
      </section>

      <!-- DRAGGABLE SPLITTER -->
      <div
        class="as-splitter"
        :class="{ dragging: draggingSplit }"
        @mousedown="onSplitMouseDown"
      />

      <!-- RIGHT PANE -->
      <section class="as-right-pane">
        <div class="as-tabs">
          <button
            class="as-tab"
            :class="{ active: state.rightTab === 'preview' }"
            @click="switchRightTab('preview')"
          >
            Preview
          </button>
          <button
            class="as-tab"
            :class="{ active: state.rightTab === 'dump' }"
            @click="switchRightTab('dump')"
          >
            Dump
          </button>
        </div>

        <PreviewPane v-if="state.rightTab === 'preview'" />
        <DumpPane v-else />

        <!-- Collapsible Console Logger -->
        <ConsoleDrawer />

        <!-- Bottom Right Status Strip -->
        <footer class="as-statusbar">
          <span class="as-status-text" :title="state.statusText">{{ state.statusText }}</span>
          <div style="display: flex; align-items: center; gap: 6px; flex-shrink: 0">
            <span
              v-if="state.selectedAnimationClipOrder.length > 0"
              style="font-size: 11px; color: var(--accent)"
              title="Selected AnimationClips (in click order)"
            >
              Clips: {{ state.selectedAnimationClipOrder.length }}
            </span>
            <span
              v-if="state.gameOptions.custom_unity_version"
              class="as-unity-ver-badge"
              title="Click to edit Game Options · Double-click to clear custom Unity version"
              @click="state.openDialog = 'game'"
              @dblclick.stop="clearCustomUnityVersion"
            >
              Custom Unity: {{ state.gameOptions.custom_unity_version }}
            </span>
            <span
              v-else-if="state.overview.unity_version"
              style="font-size: 11px"
              title="Detected Unity Version"
            >
              Unity {{ state.overview.unity_version }} · {{ state.overview.target_platform }}
            </span>
          </div>
        </footer>
      </section>
    </main>

    <!-- Modals -->
    <DialogsStudioOptionsDialog v-if="state.openDialog === 'studio'" />
    <DialogsExportOptionsDialog v-else-if="state.openDialog === 'export'" />
    <DialogsGameOptionsDialog v-else-if="state.openDialog === 'game'" />
    <DialogsAboutDialog v-else-if="state.openDialog === 'about'" />

    <!-- Drag & Drop Overlay -->
    <div v-if="isDragOver" class="as-drop-overlay">
      <div class="as-drop-box">
        Drop Unity files, AssetBundles, folders, or .asmo options to load
      </div>
    </div>
  </div>
</template>
