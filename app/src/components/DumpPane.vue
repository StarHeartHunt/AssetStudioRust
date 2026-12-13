<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount } from 'vue'
import { Copy, ChevronsUpDown, ChevronsDownUp } from '@lucide/vue'
import { stringifyLosslessJson } from '~/utils/losslessJson'

const { state, persistUiSetting, loadDump } = useAssetStudio()

const searchFilter = ref('')
const wrapText = ref(false)
const expandSignal = ref(0)
const collapseSignal = ref(0)

const ctx = ref<{ visible: boolean, x: number, y: number, name: string, rawValue: unknown }>({
  visible: false,
  x: 0,
  y: 0,
  name: '',
  rawValue: null
})

function toggleTreeView() {
  state.useDumpTreeView = !state.useDumpTreeView
  void persistUiSetting('useDumpTreeView', state.useDumpTreeView)
  if (state.lastSelectedAssetId !== null) {
    void loadDump(state.lastSelectedAssetId)
  }
}

function onCopyAll() {
  const txt = state.useDumpTreeView
    ? stringifyLosslessJson(state.dumpJson, 2)
    : state.dumpText
  if (txt) {
    void window.assetStudio.copyText(txt)
    state.statusText = 'Dump copied to clipboard.'
  }
}

function onNodeContext(payload: { x: number, y: number, name: string, rawValue: unknown }) {
  ctx.value = {
    visible: true,
    x: Math.min(payload.x, window.innerWidth - 220),
    y: Math.min(payload.y, window.innerHeight - 160),
    name: payload.name,
    rawValue: payload.rawValue
  }
}

function closeCtx() {
  ctx.value.visible = false
}

function copyCtxName() {
  void window.assetStudio.copyText(ctx.value.name)
  closeCtx()
}

function copyCtxValue() {
  const v = ctx.value.rawValue
  const text = typeof v === 'string'
    ? v
    : typeof v === 'bigint'
      ? v.toString()
      : stringifyLosslessJson(v, 2)
  void window.assetStudio.copyText(text ?? '')
  closeCtx()
}

function onDocMouseDown(e: MouseEvent) {
  if (!(e.target as HTMLElement | null)?.closest('.as-context-menu')) closeCtx()
}

onMounted(() => document.addEventListener('mousedown', onDocMouseDown))
onBeforeUnmount(() => document.removeEventListener('mousedown', onDocMouseDown))
</script>

<template>
  <div class="as-tab-body">
    <div class="as-toolbar">
      <label style="display: inline-flex; align-items: center; gap: 5px; cursor: pointer; font-size: 12px">
        <input type="checkbox" :checked="state.useDumpTreeView" @change="toggleTreeView">
        Tree View (JSON)
      </label>

      <template v-if="state.useDumpTreeView">
        <input
          v-model="searchFilter"
          class="as-input"
          style="width: 190px"
          placeholder="Highlight key / value..."
        >
        <button class="as-btn" title="Expand all (up to 500 children/node)" @click="expandSignal++">
          <ChevronsUpDown :size="12" /> Expand
        </button>
        <button class="as-btn" title="Collapse all" @click="collapseSignal++">
          <ChevronsDownUp :size="12" /> Collapse
        </button>
      </template>
      <template v-else>
        <label style="display: inline-flex; align-items: center; gap: 4px; cursor: pointer; font-size: 11.5px">
          <input v-model="wrapText" type="checkbox">
          Word wrap
        </label>
      </template>

      <div style="flex: 1" />
      <button class="as-btn" @click="onCopyAll">
        <Copy :size="12" /> Copy Dump
      </button>
    </div>

    <div
      v-if="state.dumpLoading"
      style="flex: 1; display: flex; align-items: center; justify-content: center; color: var(--text-muted)"
    >
      Generating dump...
    </div>

    <div
      v-else-if="state.lastSelectedAssetId === null"
      style="flex: 1; display: flex; align-items: center; justify-content: center; color: var(--text-muted)"
    >
      Select an asset in the Asset List to view its TypeTree dump.
    </div>

    <!-- Tree View mode -->
    <div v-else-if="state.useDumpTreeView" style="flex: 1; overflow: auto; padding: 6px 0; user-select: text">
      <JsonTreeNode
        v-if="state.dumpJson !== null && state.dumpJson !== undefined"
        node-key="Root"
        :value="state.dumpJson"
        :depth="0"
        :expand-signal="expandSignal"
        :collapse-signal="collapseSignal"
        :search-filter="searchFilter"
        @context="onNodeContext"
      />
      <div v-else style="padding: 16px; color: var(--text-muted)">
        No TypeTree JSON dump available for this asset.
      </div>
    </div>

    <!-- Plain Text mode -->
    <pre
      v-else
      class="as-code-view"
      :style="{ whiteSpace: wrapText ? 'pre-wrap' : 'pre', wordBreak: wrapText ? 'break-word' : 'normal' }"
    >{{ state.dumpText || 'No dump available for this asset.' }}</pre>

    <!-- JSON Tree Right-click Context Menu (aligned with AssetStudioMod) -->
    <div v-if="ctx.visible" class="as-context-menu" :style="{ left: `${ctx.x}px`, top: `${ctx.y}px` }">
      <button class="as-menu-item" @click="copyCtxName">
        Copy name
      </button>
      <button class="as-menu-item" @click="copyCtxValue">
        Copy value
      </button>
      <div class="as-menu-sep" />
      <button class="as-menu-item" @click="expandSignal++; closeCtx()">
        Expand all
      </button>
      <button class="as-menu-item" @click="collapseSignal++; closeCtx()">
        Collapse all
      </button>
    </div>
  </div>
</template>
