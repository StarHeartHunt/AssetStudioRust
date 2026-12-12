<script setup lang="ts">
import { computed } from 'vue'
import type { ClassStructureDto } from '~/types/assetstudio'

const { state, selectClassStructure } = useAssetStudio()

const grouped = computed(() => {
  const map = new Map<string, ClassStructureDto[]>()
  for (const cs of state.classStructures) {
    const arr = map.get(cs.unity_version) ?? []
    arr.push(cs)
    map.set(cs.unity_version, arr)
  }
  return Array.from(map.entries())
})
</script>

<template>
  <div class="as-tab-body">
    <div class="as-class-row" style="font-weight: 600; background: var(--surface-alt); border-bottom: 1px solid var(--border); cursor: default">
      <span>ID</span>
      <span>Name</span>
    </div>
    <div style="flex: 1; overflow-y: auto">
      <div v-if="grouped.length === 0" style="padding: 20px; color: var(--text-muted); text-align: center">
        No embedded TypeTree class structures loaded.
      </div>
      <template v-for="[version, list] in grouped" :key="version">
        <div class="as-classes-group">
          Unity {{ version }} ({{ list.length }} classes)
        </div>
        <div
          v-for="cs in list"
          :key="cs.id"
          class="as-class-row"
          :class="{ selected: state.selectedClassId === cs.id }"
          @click="selectClassStructure(cs.id)"
        >
          <span style="font-variant-numeric: tabular-nums">{{ cs.type_id }}</span>
          <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ cs.type_name }}</span>
        </div>
      </template>
    </div>
  </div>
</template>
