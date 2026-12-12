<script setup lang="ts">
import { computed, ref, watch, nextTick } from 'vue'
import { Trash2, Copy, X } from 'lucide-vue-next'

const { state, persistUiSetting } = useAssetStudio()

const logBodyEl = ref<HTMLElement | null>(null)

const visibleLogs = computed(() =>
  state.showDebugLogs ? state.logs : state.logs.filter(l => l.level !== 'Debug')
)

watch(
  () => visibleLogs.value.length,
  async () => {
    await nextTick()
    if (logBodyEl.value) {
      logBodyEl.value.scrollTop = logBodyEl.value.scrollHeight
    }
  }
)

async function clearLogs() {
  await window.assetStudio.clearLogs()
  state.logs = []
}

function copyLogs() {
  const txt = visibleLogs.value.map(l => `[${l.level}] ${l.message}`).join('\n')
  void window.assetStudio.copyText(txt)
  state.statusText = 'Console logs copied to clipboard.'
}

function closeConsole() {
  state.showConsole = false
  void persistUiSetting('showConsole', false)
}
</script>

<template>
  <section v-if="state.showConsole" class="as-console">
    <div class="as-toolbar" style="padding: 3px 8px">
      <span style="font-weight: 600; font-size: 11.5px">Console Logger ({{ visibleLogs.length }})</span>
      <label style="display: inline-flex; align-items: center; gap: 4px; font-size: 11.5px; cursor: pointer; margin-left: 8px">
        <input v-model="state.showDebugLogs" type="checkbox">
        Debug
      </label>
      <div style="flex: 1" />
      <button
        class="as-btn"
        style="height: 20px; padding: 0 6px"
        title="Copy logs"
        @click="copyLogs"
      >
        <Copy :size="11" />
      </button>
      <button
        class="as-btn"
        style="height: 20px; padding: 0 6px"
        title="Clear logs"
        @click="clearLogs"
      >
        <Trash2 :size="11" />
      </button>
      <button
        class="as-btn"
        style="height: 20px; padding: 0 6px"
        title="Hide console"
        @click="closeConsole"
      >
        <X :size="11" />
      </button>
    </div>
    <div ref="logBodyEl" class="as-console-body">
      <div v-if="visibleLogs.length === 0" style="color: var(--text-muted)">
        No log messages.
      </div>
      <div v-for="(entry, i) in visibleLogs" :key="i" :class="`as-log-${entry.level}`">
        [{{ entry.level }}] {{ entry.message }}
      </div>
    </div>
  </section>
</template>
