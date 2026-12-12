<script setup lang="ts">
import { ref, computed, watch } from 'vue';
import { ChevronRight, ChevronDown } from 'lucide-vue-next';

const props = defineProps<{
  nodeKey: string;
  value: unknown;
  depth: number;
  expandSignal: number;
  collapseSignal: number;
  searchFilter: string;
}>();

const emit = defineEmits<{
  (e: 'context', payload: { x: number; y: number; name: string; rawValue: unknown }): void;
}>();

const CHUNK_SIZE = 500; // Matches AssetStudioMod MAX_CHILD_ELEMENTS
const MAX_PREVIEW_LEN = 128;

const isArray = computed(() => Array.isArray(props.value));
const isObject = computed(
  () => props.value !== null && typeof props.value === 'object' && !Array.isArray(props.value)
);
const isContainer = computed(() => isArray.value || isObject.value);

const entries = computed<Array<[string, unknown]>>(() => {
  if (isArray.value) {
    return (props.value as unknown[]).map((v, i) => [`[${i}]`, v]);
  }
  if (isObject.value) {
    return Object.entries(props.value as Record<string, unknown>);
  }
  return [];
});

const expanded = ref(props.depth < 1);
const visibleLimit = ref(CHUNK_SIZE);

watch(
  () => props.expandSignal,
  (v) => {
    if (v > 0 && isContainer.value && entries.value.length <= CHUNK_SIZE) {
      expanded.value = true;
    }
  }
);

watch(
  () => props.collapseSignal,
  (v) => {
    if (v > 0 && props.depth > 0) {
      expanded.value = false;
    }
  }
);

const visibleEntries = computed(() => entries.value.slice(0, visibleLimit.value));
const remainingCount = computed(() => Math.max(0, entries.value.length - visibleLimit.value));

const scalarText = computed(() => {
  if (props.value === null) return 'null';
  if (typeof props.value === 'string') {
    const s = props.value.length > MAX_PREVIEW_LEN ? `${props.value.slice(0, MAX_PREVIEW_LEN)}…` : props.value;
    return JSON.stringify(s);
  }
  return String(props.value);
});

const scalarClass = computed(() => {
  if (typeof props.value === 'string') return 'as-json-str';
  if (typeof props.value === 'number') return 'as-json-num';
  if (typeof props.value === 'boolean' || props.value === null) return 'as-json-bool';
  return '';
});

const isMatch = computed(() => {
  const q = props.searchFilter.trim().toLowerCase();
  if (!q) return false;
  if (props.nodeKey.toLowerCase().includes(q)) return true;
  if (!isContainer.value && String(props.value).toLowerCase().includes(q)) return true;
  return false;
});

function onContextMenu(e: MouseEvent) {
  e.preventDefault();
  e.stopPropagation();
  emit('context', {
    x: e.clientX,
    y: e.clientY,
    name: props.nodeKey,
    rawValue: props.value,
  });
}
</script>

<template>
  <div>
    <div
      class="as-json-node"
      :style="{
        paddingLeft: `${depth * 16 + 6}px`,
        background: isMatch ? 'var(--accent-soft)' : undefined,
      }"
      @click="isContainer && (expanded = !expanded)"
      @contextmenu="onContextMenu"
    >
      <span
        style="
          display: inline-flex;
          width: 14px;
          vertical-align: middle;
          opacity: 0.7;
          margin-right: 2px;
        "
      >
        <template v-if="isContainer">
          <ChevronDown v-if="expanded" :size="12" />
          <ChevronRight v-else :size="12" />
        </template>
      </span>
      <span class="as-json-key">{{ nodeKey }}</span>
      <span style="color: var(--text-muted)">: </span>
      <template v-if="isArray">
        <span style="color: var(--text-muted)">Array[{{ entries.length }}]</span>
      </template>
      <template v-else-if="isObject">
        <span style="color: var(--text-muted)">Object ({{ entries.length }})</span>
      </template>
      <template v-else>
        <span :class="scalarClass" :title="typeof value === 'string' && value.length > 128 ? value : undefined">
          {{ scalarText }}
        </span>
      </template>
    </div>

    <template v-if="isContainer && expanded">
      <JsonTreeNode
        v-for="[k, v] in visibleEntries"
        :key="k"
        :node-key="k"
        :value="v"
        :depth="depth + 1"
        :expand-signal="expandSignal"
        :collapse-signal="collapseSignal"
        :search-filter="searchFilter"
        @context="emit('context', $event)"
      />
      <div
        v-if="remainingCount > 0"
        class="as-json-node"
        :style="{ paddingLeft: `${(depth + 1) * 16 + 22}px`, color: 'var(--accent)', cursor: 'pointer' }"
        @click="visibleLimit += CHUNK_SIZE"
      >
        … Show {{ Math.min(CHUNK_SIZE, remainingCount) }} more ({{ remainingCount }} remaining)
      </div>
    </template>
  </div>
</template>
