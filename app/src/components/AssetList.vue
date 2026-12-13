<script setup lang="ts">
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue'
import { useVirtualizer } from '@tanstack/vue-virtual'
import type { AssetItemDto, FilterMode, SortColumn } from '~/types/assetstudio'

const {
  state,
  isWeb,
  applyFilterAndSort,
  sortByColumn,
  selectAssets,
  jumpToAssets,
  jumpToSceneNode,
  runExport,
  runExportAnimator,
  runExportLive2D
} = useAssetStudio()

const scrollEl = ref<HTMLElement | null>(null)
const filterInput = ref(state.searchText)
let debounceTimer: ReturnType<typeof setTimeout> | null = null

function cancelDebounce() {
  if (debounceTimer) {
    clearTimeout(debounceTimer)
    debounceTimer = null
  }
}

watch(
  () => state.searchText,
  (v) => {
    if (filterInput.value !== v) {
      cancelDebounce()
      filterInput.value = v
    }
  }
)

watch(
  () => state.busy,
  (busy) => {
    if (busy) cancelDebounce()
  }
)

function onFilterInput() {
  state.searchText = filterInput.value
  cancelDebounce()
  if (state.busy) return
  // 800ms debounce matching AssetStudioMod
  debounceTimer = setTimeout(() => {
    debounceTimer = null
    void applyFilterAndSort()
  }, 800)
}

function onFilterImmediate() {
  cancelDebounce()
  state.searchText = filterInput.value
  void applyFilterAndSort()
}

function onFilterModeChange(e: Event) {
  state.filterMode = (e.target as HTMLSelectElement).value as FilterMode
  void applyFilterAndSort()
}

function onHistorySelect(e: Event) {
  const val = (e.target as HTMLSelectElement).value
  if (!val) return
  filterInput.value = val
  state.searchText = val
  void applyFilterAndSort()
}

const isRegexMode = computed(() => state.filterMode === 'RegexName' || state.filterMode === 'RegexContainer')
const regexClass = computed(() => {
  if (!isRegexMode.value || !filterInput.value.trim()) return ''
  return state.regexError ? 'regex-invalid' : 'regex-valid'
})

const rowVirtualizer = useVirtualizer(
  computed(() => ({
    count: state.visibleAssetIds.length,
    getScrollElement: () => scrollEl.value,
    estimateSize: () => 24,
    overscan: 20
  }))
)

function getAssetAt(rowIndex: number): AssetItemDto | undefined {
  const id = state.visibleAssetIds[rowIndex]
  return id !== undefined ? state.assetsById.get(id) : undefined
}

function onRowClick(rowIndex: number, e: MouseEvent) {
  const asset = getAssetAt(rowIndex)
  if (!asset) return

  if (e.shiftKey && state.lastClickedAssetRowIdx !== null) {
    const start = Math.min(state.lastClickedAssetRowIdx, rowIndex)
    const end = Math.max(state.lastClickedAssetRowIdx, rowIndex)
    const next = new Set(e.ctrlKey || e.metaKey ? state.selectedAssetIds : [])
    for (let i = start; i <= end; i++) {
      const id = state.visibleAssetIds[i]
      if (id !== undefined) next.add(id)
    }
    selectAssets(next, asset.id)
  } else if (e.ctrlKey || e.metaKey) {
    const next = new Set(state.selectedAssetIds)
    if (next.has(asset.id)) {
      next.delete(asset.id)
    } else {
      next.add(asset.id)
    }
    state.lastClickedAssetRowIdx = rowIndex
    selectAssets(next, next.has(asset.id) ? asset.id : state.lastSelectedAssetId)
  } else {
    state.lastClickedAssetRowIdx = rowIndex
    selectAssets(new Set([asset.id]), asset.id)
  }
}

// Right-click Context Menu
const ctxMenu = ref<{
  visible: boolean
  x: number
  y: number
  colName: string
  cellValue: string
  targetAsset: AssetItemDto | null
}>({
  visible: false,
  x: 0,
  y: 0,
  colName: 'Name',
  cellValue: '',
  targetAsset: null
})

function onRowContextMenu(rowIndex: number, colName: string, cellValue: string, e: MouseEvent) {
  e.preventDefault()
  const asset = getAssetAt(rowIndex)
  if (!asset) return
  if (!state.selectedAssetIds.has(asset.id)) {
    state.lastClickedAssetRowIdx = rowIndex
    selectAssets(new Set([asset.id]), asset.id)
  }
  ctxMenu.value = {
    visible: true,
    x: Math.min(e.clientX, window.innerWidth - 260),
    y: Math.min(e.clientY, window.innerHeight - 320),
    colName,
    cellValue,
    targetAsset: asset
  }
}

function closeCtx() {
  ctxMenu.value.visible = false
}

function onDocMouseDown(e: MouseEvent) {
  if (!(e.target as HTMLElement | null)?.closest('.as-context-menu')) closeCtx()
}

onMounted(() => document.addEventListener('mousedown', onDocMouseDown))
onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onDocMouseDown)
  if (debounceTimer) clearTimeout(debounceTimer)
})

function copyCellValue() {
  void window.assetStudio.copyText(ctxMenu.value.cellValue)
  closeCtx()
}

function showOriginalFile(targetPath: string) {
  closeCtx()
  void window.assetStudio.showItemInFolder(targetPath)
}

const selectedList = computed<AssetItemDto[]>(() =>
  Array.from(state.selectedAssetIds)
    .map(id => state.assetsById.get(id))
    .filter((x): x is AssetItemDto => Boolean(x))
)

const hasAnimatorAndClips = computed(
  () => selectedList.value.some(a => a.type_string === 'Animator') && state.selectedAnimationClipOrder.length > 0
)
const hasLive2DSelected = computed(() => selectedList.value.some(a => a.is_live2d_model))
const hasLive2DAndClips = computed(() => hasLive2DSelected.value && state.selectedAnimationClipOrder.length > 0)
const singleSelected = computed(() => (selectedList.value.length === 1 ? selectedList.value[0] : null))

function showParentTexture() {
  closeCtx()
  if (state.previewPayload?.kind === 'Image' && state.previewPayload.parent_texture_asset_id !== null) {
    jumpToAssets([state.previewPayload.parent_texture_asset_id])
  }
}

function sortIndicator(col: SortColumn): string {
  if (state.sortColumn !== col) return ''
  return state.reverseSort ? '▼' : '▲'
}
</script>

<template>
  <div class="as-tab-body">
    <!-- Filter Toolbar -->
    <div class="as-toolbar">
      <input
        v-model="filterInput"
        class="as-input"
        :class="regexClass"
        style="flex: 1"
        placeholder=" Filter "
        @input="onFilterInput"
        @keydown.enter="onFilterImmediate"
      >
      <select
        v-if="state.searchHistory.length"
        class="as-select"
        style="max-width: 90px"
        title="Search history"
        @change="onHistorySelect"
      >
        <option value="">
          History
        </option>
        <option v-for="h in state.searchHistory" :key="h" :value="h">
          {{ h }}
        </option>
      </select>
      <select class="as-select" :value="state.filterMode" @change="onFilterModeChange">
        <option value="Include">
          Include
        </option>
        <option value="Exclude">
          Exclude
        </option>
        <option value="RegexName">
          Regex (Name)
        </option>
        <option value="RegexContainer">
          Regex (Container)
        </option>
      </select>
    </div>

    <!-- Table Header -->
    <div class="as-table-header">
      <div class="as-th" @click="sortByColumn('Name')">
        Name <span>{{ sortIndicator('Name') }}</span>
      </div>
      <div class="as-th" @click="sortByColumn('Container')">
        Container <span>{{ sortIndicator('Container') }}</span>
      </div>
      <div class="as-th" @click="sortByColumn('Type')">
        Type <span>{{ sortIndicator('Type') }}</span>
      </div>
      <div class="as-th" @click="sortByColumn('PathId')">
        PathID <span>{{ sortIndicator('PathId') }}</span>
      </div>
      <div class="as-th" @click="sortByColumn('Size')">
        Size <span>{{ sortIndicator('Size') }}</span>
      </div>
    </div>

    <!-- Virtualized Rows -->
    <div ref="scrollEl" class="as-table-scroll">
      <div :style="{ height: `${rowVirtualizer.getTotalSize()}px`, width: '100%', position: 'relative' }">
        <div
          v-for="vRow in rowVirtualizer.getVirtualItems()"
          :key="vRow.index"
          class="as-tr"
          :class="{ selected: getAssetAt(vRow.index) && state.selectedAssetIds.has(getAssetAt(vRow.index)!.id) }"
          :style="{
            position: 'absolute',
            top: 0,
            left: 0,
            width: '100%',
            transform: `translateY(${vRow.start}px)`
          }"
          @click="onRowClick(vRow.index, $event)"
        >
          <template v-if="getAssetAt(vRow.index)">
            <div
              class="as-td"
              :title="getAssetAt(vRow.index)!.name"
              @contextmenu="onRowContextMenu(vRow.index, 'Name', getAssetAt(vRow.index)!.name, $event)"
            >
              {{ getAssetAt(vRow.index)!.name }}
            </div>
            <div
              class="as-td"
              :title="getAssetAt(vRow.index)!.container"
              @contextmenu="onRowContextMenu(vRow.index, 'Container', getAssetAt(vRow.index)!.container, $event)"
            >
              {{ getAssetAt(vRow.index)!.container }}
            </div>
            <div
              class="as-td"
              @contextmenu="onRowContextMenu(vRow.index, 'Type', getAssetAt(vRow.index)!.type_string, $event)"
            >
              {{ getAssetAt(vRow.index)!.type_string }}
            </div>
            <div
              class="as-td num"
              @contextmenu="onRowContextMenu(vRow.index, 'PathID', String(getAssetAt(vRow.index)!.path_id), $event)"
            >
              {{ getAssetAt(vRow.index)!.path_id }}
            </div>
            <div
              class="as-td num"
              @contextmenu="onRowContextMenu(vRow.index, 'Size', String(getAssetAt(vRow.index)!.full_size), $event)"
            >
              {{ getAssetAt(vRow.index)!.full_size }}
            </div>
          </template>
        </div>
      </div>
    </div>

    <!-- Context Menu -->
    <div v-if="ctxMenu.visible" class="as-context-menu" :style="{ left: `${ctxMenu.x}px`, top: `${ctxMenu.y}px` }">
      <button
        v-if="singleSelected"
        class="as-menu-item"
        @click="copyCellValue"
      >
        Copy {{ ctxMenu.colName }}
      </button>
      <button class="as-menu-item" @click="closeCtx(); runExport('selected', 'convert')">
        Export selected assets
      </button>
      <button class="as-menu-item" @click="closeCtx(); runExport('selected', 'dump')">
        Dump selected assets (.txt)
      </button>
      <button class="as-menu-item" @click="closeCtx(); runExport('selected', 'jsondump')">
        JSON Dump selected assets
      </button>
      <button class="as-menu-item" @click="closeCtx(); runExport('selected', 'raw')">
        Export Raw (.dat)
      </button>

      <template v-if="hasAnimatorAndClips">
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeCtx(); runExportAnimator(false)">
          Export Animator + selected AnimationClips
        </button>
      </template>

      <template v-if="hasLive2DSelected">
        <div class="as-menu-sep" />
        <button class="as-menu-item" @click="closeCtx(); runExportLive2D('selected')">
          Export as Live2D model(s)
        </button>
        <button v-if="hasLive2DAndClips" class="as-menu-item" @click="closeCtx(); runExportLive2D('selectedWithClips')">
          Export Live2D model + selected AnimationClips
        </button>
      </template>

      <template v-if="singleSelected">
        <div class="as-menu-sep" />
        <button
          v-if="singleSelected.type_string === 'Sprite' && state.previewPayload?.kind === 'Image' && state.previewPayload.parent_texture_asset_id !== null"
          class="as-menu-item"
          @click="showParentTexture"
        >
          Show parent Texture2D asset
        </button>
        <button
          v-if="singleSelected.tree_node_id !== null"
          class="as-menu-item"
          @click="closeCtx(); jumpToSceneNode(singleSelected.tree_node_id!)"
        >
          Go to scene hierarchy
        </button>
        <button
          v-if="!isWeb && singleSelected.original_path"
          class="as-menu-item"
          @click="showOriginalFile(singleSelected.original_path!)"
        >
          Show original file
        </button>
      </template>
    </div>
  </div>
</template>
