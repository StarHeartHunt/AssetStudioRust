<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { X, FolderOpen } from 'lucide-vue-next'
import type { StudioOptions } from '~/types/assetstudio'

const { state, isWeb, saveStudioOptions, selectAssemblyFolder } = useAssetStudio()

const draft = ref<StudioOptions>({ ...state.studioOptions })

onMounted(() => {
  draft.value = { ...state.studioOptions }
})

async function pickCacheDir() {
  const dir = await window.assetStudio.openFolder('Select Custom Bundle Disk Cache Folder')
  if (dir) draft.value.custom_cache_path = dir
}

async function clearAssemblyFolder() {
  await window.assetStudio.setAssemblyFolder(null)
  state.assemblyFolder = null
  state.statusText = 'Cleared assembly folder.'
}

async function onApply() {
  await saveStudioOptions(draft.value)
  state.statusText = 'Studio options saved.'
  state.openDialog = null
}
</script>

<template>
  <div class="as-modal-backdrop" @mousedown.self="state.openDialog = null">
    <div class="as-modal">
      <div class="as-modal-header">
        <span>Studio Options</span>
        <button class="as-btn" style="padding: 0 6px" @click="state.openDialog = null">
          <X :size="14" />
        </button>
      </div>

      <div class="as-modal-body">
        <fieldset class="as-fieldset">
          <legend>Asset Loading</legend>
          <div class="as-row">
            <label>
              <input v-model="draft.display_all" type="checkbox">
              Display all assets (include Transform, GameObject, MonoScript, etc.)
            </label>
          </div>
          <div class="as-row">
            <label>
              <input v-model="draft.build_tree_structure" type="checkbox">
              Build Scene Hierarchy tree on load
            </label>
          </div>
          <div class="as-row">
            <label>
              <input v-model="draft.parse_by_typetree" type="checkbox">
              Parse assets using embedded TypeTree when available
            </label>
          </div>
          <div class="as-row">
            <label>
              <input v-model="draft.mesh_pre_processing" type="checkbox">
              Enable Mesh pre-processing
            </label>
          </div>
        </fieldset>

        <fieldset v-if="!isWeb" class="as-fieldset">
          <legend>Memory &amp; Disk Cache</legend>
          <div class="as-row">
            <label>
              <input v-model="draft.decompress_to_disk" type="checkbox">
              Decompress large AssetBundles to disk cache (lowers RAM usage)
            </label>
          </div>
          <div class="as-row">
            <input
              :value="draft.custom_cache_path || ''"
              class="as-input"
              style="flex: 1"
              readonly
              placeholder="Default system temp directory"
            >
            <button class="as-btn" @click="pickCacheDir">
              <FolderOpen :size="13" /> Browse...
            </button>
            <button v-if="draft.custom_cache_path" class="as-btn" @click="draft.custom_cache_path = null">
              Clear
            </button>
          </div>
        </fieldset>

        <fieldset class="as-fieldset">
          <legend>Managed / DummyDll Assembly Folder (MonoBehaviour TypeTree)</legend>
          <div class="as-row">
            <input
              :value="state.assemblyFolder || ''"
              class="as-input"
              style="flex: 1"
              readonly
              placeholder="None selected (optional, enables MonoBehaviour deserialization)"
            >
            <button class="as-btn" @click="selectAssemblyFolder">
              <FolderOpen :size="13" /> Browse...
            </button>
            <button v-if="state.assemblyFolder" class="as-btn" @click="clearAssemblyFolder">
              Clear
            </button>
          </div>
        </fieldset>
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
