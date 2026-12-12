<script setup lang="ts">
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue'
import { useVirtualizer } from '@tanstack/vue-virtual'
import { ChevronRight, ChevronDown, Box, Folder } from 'lucide-vue-next'
import type { AssetItemDto } from '~/types/assetstudio'

const {
  state,
  toggleSceneNodeCheck,
  checkAllSceneNodes,
  jumpToAssets
} = useAssetStudio()

const scrollEl = ref<HTMLElement | null>(null)
const expandedIds = ref<Set<number>>(new Set())
const searchQuery = ref('')
const exactSearch = ref(false)
const searchResults = ref<number[]>([])
const searchIdx = ref(-1)

// Auto-expand file root nodes whenever a new scene loads
watch(
  () => state.scene.roots,
  (roots) => {
    expandedIds.value = new Set(roots)
    searchResults.value = []
    searchIdx.value = -1
  },
  { immediate: true }
)

// Auto-expand ancestors when jumping from Asset List -> Scene Hierarchy
watch(
  () => state.selectedSceneNodeId,
  (nid) => {
    if (nid === null) return
    const next = new Set(expandedIds.value)
    let cur = state.scene.nodes[nid]?.parent_id ?? null
    while (cur !== null) {
      next.add(cur)
      cur = state.scene.nodes[cur]?.parent_id ?? null
    }
    expandedIds.value = next
  }
)

interface FlatTreeRow {
  id: number
  depth: number
  hasChildren: boolean
  expanded: boolean
}

const flatRows = computed<FlatTreeRow[]>(() => {
  const out: FlatTreeRow[] = []
  const walk = (id: number, depth: number) => {
    const node = state.scene.nodes[id]
    if (!node) return
    const hasChildren = node.children.length > 0
    const expanded = expandedIds.value.has(id)
    out.push({ id, depth, hasChildren, expanded })
    if (hasChildren && expanded) {
      for (const ch of node.children) walk(ch, depth + 1)
    }
  }
  for (const r of state.scene.roots) walk(r, 0)
  return out
})

const rowVirtualizer = useVirtualizer(
  computed(() => ({
    count: flatRows.value.length,
    getScrollElement: () => scrollEl.value,
    estimateSize: () => 23,
    overscan: 20
  }))
)

function toggleExpand(id: number) {
  const next = new Set(expandedIds.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  expandedIds.value = next
}

function expandAll() {
  if (state.scene.nodes.length > 2000) {
    state.statusText = 'Too many elements to expand all.'
    return
  }
  expandedIds.value = new Set(state.scene.nodes.map(n => n.id))
}

function collapseAll() {
  expandedIds.value = new Set()
}

function onSearchEdit() {
  searchResults.value = []
  searchIdx.value = -1
}

function onSearchEnter() {
  const q = searchQuery.value.trim().toLowerCase()
  if (!q) return
  if (searchResults.value.length === 0) {
    const hits: number[] = []
    const dfs = (id: number) => {
      const node = state.scene.nodes[id]
      if (!node) return
      const nameLower = node.name.toLowerCase()
      if (exactSearch.value ? nameLower === q : nameLower.includes(q)) {
        hits.push(id)
      }
      for (const ch of node.children) dfs(ch)
    }
    for (const r of state.scene.roots) dfs(r)
    searchResults.value = hits
    searchIdx.value = -1
  }
  if (searchResults.value.length === 0) {
    state.statusText = `No Scene Hierarchy matches for "${searchQuery.value}".`
    return
  }
  searchIdx.value = (searchIdx.value + 1) % searchResults.value.length
  const hitId = searchResults.value[searchIdx.value]
  if (hitId === undefined) return
  state.selectedSceneNodeId = hitId
  state.statusText = `Scene match ${searchIdx.value + 1} / ${searchResults.value.length}: ${state.scene.nodes[hitId]?.full_path}`
}

// Right-click Context Menu
const ctx = ref<{ visible: boolean, x: number, y: number, nodeId: number | null }>({
  visible: false,
  x: 0,
  y: 0,
  nodeId: null
})

const relatedAssets = computed<AssetItemDto[]>(() => {
  if (ctx.value.nodeId === null) return []
  const res: AssetItemDto[] = []
  for (const id of state.visibleAssetIds) {
    const a = state.assetsById.get(id)
    if (a && a.tree_node_id === ctx.value.nodeId) res.push(a)
  }
  return res
})

function openCtx(nodeId: number, e: MouseEvent) {
  e.preventDefault()
  state.selectedSceneNodeId = nodeId
  ctx.value = {
    visible: true,
    x: Math.min(e.clientX, window.innerWidth - 260),
    y: Math.min(e.clientY, window.innerHeight - 280),
    nodeId
  }
}

function closeCtx() {
  ctx.value.visible = false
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
      <input
        v-model="searchQuery"
        class="as-input"
        style="flex: 1"
        placeholder=" Search (Enter to cycle) "
        @input="onSearchEdit"
        @keydown.enter="onSearchEnter"
      >
      <label style="display: inline-flex; align-items: center; gap: 4px; font-size: 11.5px; cursor: pointer">
        <input v-model="exactSearch" type="checkbox" @change="onSearchEdit">
        Exact
      </label>
    </div>

    <div ref="scrollEl" class="as-tree-scroll">
      <div :style="{ height: `${rowVirtualizer.getTotalSize()}px`, width: '100%', position: 'relative' }">
        <div
          v-for="vRow in rowVirtualizer.getVirtualItems()"
          :key="vRow.index"
          class="as-tree-row"
          :class="{ selected: flatRows[vRow.index] && state.selectedSceneNodeId === flatRows[vRow.index]!.id }"
          :style="{
            position: 'absolute',
            top: 0,
            left: 0,
            width: '100%',
            paddingLeft: `${(flatRows[vRow.index]?.depth ?? 0) * 16 + 6}px`,
            transform: `translateY(${vRow.start}px)`
          }"
          @click="flatRows[vRow.index] && (state.selectedSceneNodeId = flatRows[vRow.index]!.id)"
          @contextmenu="flatRows[vRow.index] && openCtx(flatRows[vRow.index]!.id, $event)"
        >
          <template v-if="flatRows[vRow.index]">
            <span
              class="as-tree-toggle"
              @click.stop="flatRows[vRow.index]!.hasChildren && toggleExpand(flatRows[vRow.index]!.id)"
            >
              <template v-if="flatRows[vRow.index]!.hasChildren">
                <ChevronDown v-if="flatRows[vRow.index]!.expanded" :size="13" />
                <ChevronRight v-else :size="13" />
              </template>
            </span>

            <input
              type="checkbox"
              :checked="state.checkedSceneNodeIds.has(flatRows[vRow.index]!.id)"
              @click.stop
              @change="toggleSceneNodeCheck(flatRows[vRow.index]!.id, ($event.target as HTMLInputElement).checked)"
            >

            <Folder
              v-if="state.scene.nodes[flatRows[vRow.index]!.id]?.game_object_path_id === null"
              :size="13"
              style="opacity: 0.7; flex-shrink: 0"
            />
            <Box
              v-else
              :size="13"
              :style="{
                color: state.scene.nodes[flatRows[vRow.index]!.id]?.has_mesh ? 'var(--accent)' : 'var(--text-muted)',
                flexShrink: 0
              }"
            />
            <span>{{ state.scene.nodes[flatRows[vRow.index]!.id]?.name }}</span>
          </template>
        </div>
      </div>
    </div>

    <!-- Context Menu -->
    <div v-if="ctx.visible" class="as-context-menu" :style="{ left: `${ctx.x}px`, top: `${ctx.y}px` }">
      <div class="as-menu-header">
        Related assets ({{ relatedAssets.length }})
      </div>
      <template v-if="relatedAssets.length > 0">
        <button
          v-if="relatedAssets.length > 1"
          class="as-menu-item"
          @click="closeCtx(); jumpToAssets(relatedAssets.map((a) => a.id))"
        >
          Select all ({{ relatedAssets.length }})
        </button>
        <button
          v-for="a in relatedAssets.slice(0, 12)"
          :key="a.id"
          class="as-menu-item"
          @click="closeCtx(); jumpToAssets([a.id])"
        >
          ({{ a.type_string }}) {{ a.name }}
        </button>
      </template>
      <div v-else style="padding: 4px 10px; font-size: 11.5px; color: var(--text-muted)">
        No visible related assets
      </div>

      <div class="as-menu-sep" />
      <button class="as-menu-item" @click="closeCtx(); checkAllSceneNodes(true)">
        Select all
      </button>
      <button class="as-menu-item" @click="closeCtx(); checkAllSceneNodes(false)">
        Clear selection
      </button>
      <div class="as-menu-sep" />
      <button class="as-menu-item" @click="closeCtx(); expandAll()">
        Expand all
      </button>
      <button class="as-menu-item" @click="closeCtx(); collapseAll()">
        Collapse all
      </button>
    </div>
  </div>
</template>
