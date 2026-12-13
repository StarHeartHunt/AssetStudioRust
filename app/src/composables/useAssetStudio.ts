import { reactive, computed, toRaw, markRaw } from 'vue'
import type {
  AssetItemDto,
  ClassStructureDto,
  ColorTheme,
  ExportOptions,
  ExportSummary,
  FilterMode,
  GameOptions,
  LogEntry,
  PreviewPayload,
  SceneHierarchyPayload,
  SessionOverview,
  SortColumn,
  SpriteMaskMode,
  StudioOptions
} from '~/types/assetstudio'

const EMPTY_OVERVIEW: SessionOverview = {
  product_name: '',
  unity_version: '',
  target_platform: '',
  is_tuanjie: false,
  file_count: 0,
  asset_count: 0,
  available_types: [],
  has_live2d_models: false
}

const state = reactive({
  overview: { ...EMPTY_OVERVIEW } as SessionOverview,
  // Complete loaded asset metadata map indexed by id
  assetsById: new Map<number, AssetItemDto>(),
  // Filtered & sorted asset ids returned by Rust engine
  visibleAssetIds: [] as number[],
  // Selected asset ids & click-ordered AnimationClip ids (AssetStudioMod feature!)
  selectedAssetIds: new Set<number>(),
  selectedAnimationClipOrder: [] as number[],
  lastSelectedAssetId: null as number | null,
  lastClickedAssetRowIdx: null as number | null,

  // Scene hierarchy
  scene: { roots: [], nodes: [] } as SceneHierarchyPayload,
  checkedSceneNodeIds: new Set<number>(),
  selectedSceneNodeId: null as number | null,

  // Asset classes
  classStructures: [] as ClassStructureDto[],
  selectedClassId: null as number | null,

  // Tabs
  leftTab: 'assets' as 'scene' | 'assets' | 'classes',
  rightTab: 'preview' as 'preview' | 'dump',

  // Search / filter / sort
  searchText: '',
  searchHistory: [] as string[],
  filterMode: 'Include' as FilterMode,
  regexError: null as string | null,
  selectedTypes: ['All'] as string[],
  sortColumn: null as SortColumn | null,
  reverseSort: false,

  // Preview state
  previewPayload: null as PreviewPayload | null,
  previewLoading: false,
  textureChannels: [true, true, true, true] as [boolean, boolean, boolean, boolean],
  spriteKeepOrigSize: true,
  spriteShowBorder: false,
  spriteMaskMode: 'Preview' as SpriteMaskMode,
  meshWireframeMode: 0 as 0 | 1 | 2, // 0=Fill, 1=Wireframe, 2=Fill+Wireframe
  meshShadeMode: 0 as 0 | 1, // 0=Normal light, 1=Vertex colors
  meshNormalMode: 0 as 0 | 1, // 0=Mesh normals, 1=Smooth recalculated normals
  shaderTarget: 'glsl' as 'glsl' | 'hlsl' | 'wgsl' | 'spirv',

  // Dump state
  dumpText: '',
  dumpJson: null as unknown,
  dumpLoading: false,

  // UI toggles (persisted)
  enablePreview: true,
  displayInfo: true,
  autoplayAudio: false,
  useDumpTreeView: false,
  showConsole: false,
  showDebugLogs: false,
  colorTheme: 'system' as ColorTheme,

  // Engine options
  studioOptions: {
    display_all: false,
    build_tree_structure: true,
    parse_by_typetree: true,
    mesh_pre_processing: false,
    decompress_to_disk: false,
    custom_cache_path: null
  } as StudioOptions,
  exportOptions: null as ExportOptions | null,
  gameOptions: {
    custom_unity_version: null,
    custom_block_info_compression: 'Auto',
    custom_block_compression: 'Auto',
    tuanjie_mesh_parsing_mode: 'Auto'
  } as GameOptions,
  assemblyFolder: null as string | null,

  // Progress / Status / Logs
  busy: false,
  progressLabel: '',
  statusText: 'Ready to go',
  logs: [] as LogEntry[],

  // Dialogs
  openDialog: null as null | 'studio' | 'export' | 'game' | 'about'
})

let initialized = false
let sessionGeneration = 0
let loadSeq = 0
let resetSeq = 0
let filterSeq = 0
let previewSeq = 0
let dumpSeq = 0
let sessionTransitioning = false
let sessionOpQueue: Promise<void> = Promise.resolve()

function enqueueSessionOp<T>(fn: () => Promise<T>): Promise<T> {
  const prev = sessionOpQueue
  let release!: () => void
  sessionOpQueue = new Promise<void>((resolve) => {
    release = resolve
  })
  return prev.then(fn).finally(() => release())
}

function toPlain<T>(value: T): T {
  if (value === null || value === undefined || typeof value !== 'object') {
    return value
  }
  const raw = toRaw(value)
  if (Array.isArray(raw)) {
    return raw.map(item => toPlain(item)) as unknown as T
  }
  const out: Record<string, unknown> = {}
  for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
    out[k] = toPlain(v)
  }
  return out as T
}

export function useAssetStudio() {
  const api = () => window.assetStudio
  const runtimeConfig = useRuntimeConfig()
  const appVersion = String(runtimeConfig.public.appVersion || '0.0.0')
  const appBaseURL = String(runtimeConfig.app?.baseURL || '/')
  const logoUrl = `${appBaseURL.endsWith('/') ? appBaseURL : `${appBaseURL}/`}logo.png`
  const isWeb = computed(() => Boolean(typeof window !== 'undefined' && window.assetStudio?.isWeb))

  const effectiveTheme = computed<'light' | 'dark'>(() => {
    if (state.colorTheme === 'light' || state.colorTheme === 'dark') {
      return state.colorTheme
    }
    if (typeof window !== 'undefined' && window.matchMedia('(prefers-color-scheme: dark)').matches) {
      return 'dark'
    }
    return 'light'
  })

  function applyTheme() {
    if (typeof document !== 'undefined') {
      document.documentElement.setAttribute('data-theme', effectiveTheme.value)
    }
  }

  async function init() {
    if (initialized || typeof window === 'undefined' || !window.assetStudio) return
    initialized = true
    try {
      const [saved, studioOpts, exportOpts, gameOpts, asmDir] = await Promise.all([
        api().loadSettings(),
        api().getStudioOptions(),
        api().getExportOptions(),
        api().getGameOptions(),
        api().getAssemblyFolder()
      ])
      state.studioOptions = studioOpts
      state.exportOptions = exportOpts
      state.gameOptions = gameOpts
      state.assemblyFolder = asmDir
      if (typeof saved.enablePreview === 'boolean') state.enablePreview = saved.enablePreview
      if (typeof saved.displayInfo === 'boolean') state.displayInfo = saved.displayInfo
      if (typeof saved.autoplayAudio === 'boolean') state.autoplayAudio = saved.autoplayAudio
      if (typeof saved.useDumpTreeView === 'boolean') state.useDumpTreeView = saved.useDumpTreeView
      if (typeof saved.showConsole === 'boolean') state.showConsole = saved.showConsole
      if (typeof saved.colorTheme === 'string') state.colorTheme = saved.colorTheme as ColorTheme
      applyTheme()
    } catch (e) {
      state.statusText = `Init error: ${e}`
    }
  }

  async function persistUiSetting(key: string, value: unknown) {
    await api().saveSettings({ [key]: toPlain(value) })
  }

  function setColorTheme(theme: ColorTheme) {
    state.colorTheme = theme
    applyTheme()
    void persistUiSetting('colorTheme', theme)
  }

  async function refreshLogs() {
    try {
      state.logs = await api().getLogs()
    } catch {
      // ignore
    }
  }

  async function updateWindowTitle() {
    const ov = state.overview
    if (ov.file_count === 0) {
      await api().setTitle(`AssetStudioRust v${appVersion}`)
      return
    }
    const tj = ov.is_tuanjie ? ' - Tuanjie Engine' : ''
    await api().setTitle(
      `AssetStudioRust v${appVersion} - ${ov.product_name || 'no productName'} - ${ov.unity_version} - ${ov.target_platform}${tj}`
    )
  }

  function applyClearedFrontendState() {
    state.overview = { ...EMPTY_OVERVIEW }
    state.assetsById = new Map()
    state.visibleAssetIds = []
    state.selectedAssetIds = new Set()
    state.selectedAnimationClipOrder = []
    state.lastSelectedAssetId = null
    state.lastClickedAssetRowIdx = null
    state.scene = { roots: [], nodes: [] }
    state.checkedSceneNodeIds = new Set()
    state.selectedSceneNodeId = null
    state.classStructures = []
    state.selectedClassId = null
    state.selectedTypes = ['All']
    state.searchText = ''
    state.filterMode = 'Include'
    state.regexError = null
    state.sortColumn = null
    state.reverseSort = false
    state.previewPayload = null
    state.previewLoading = false
    state.dumpText = ''
    state.dumpJson = null
    state.dumpLoading = false
    state.busy = false
    state.progressLabel = ''
    state.statusText = 'Ready to go'
  }

  async function resetSession() {
    const reqResetSeq = ++resetSeq
    const reqLoadSeq = ++loadSeq
    sessionGeneration++
    filterSeq++
    previewSeq++
    dumpSeq++
    // Immediately clear UI busy/progress state so resetting during an active load
    // never leaves the spinner stuck on screen, and immediately signal backend clear.
    state.busy = false
    state.progressLabel = ''
    const clearPromise = api().clear()
    await enqueueSessionOp(async () => {
      await clearPromise
      if (reqResetSeq !== resetSeq || reqLoadSeq !== loadSeq) return
      applyClearedFrontendState()
      await updateWindowTitle()
    })
  }

  async function loadPaths(paths: string[]) {
    if (!paths.length) return
    // Check if only .asmo files were dropped/selected
    const asmoFiles = paths.filter(p => p.toLowerCase().endsWith('.asmo'))
    const assetFiles = paths.filter(p => !p.toLowerCase().endsWith('.asmo'))

    if (asmoFiles.length > 0 && assetFiles.length === 0) {
      let failedMsg: string | null = null
      for (const f of asmoFiles) {
        try {
          state.gameOptions = await api().loadAsmoFile(f)
        } catch (e) {
          failedMsg = `Failed to load .asmo: ${e}`
        }
      }
      state.statusText = failedMsg ?? `Loaded ${asmoFiles.length} Game Options (.asmo) file(s).`
      return
    }

    // Serialize session-replacing loads so a prior committed load always finishes syncing
    // its metadata before the next load begins — preventing frontend/backend divergence
    // when a subsequent load or metadata fetch fails.
    const queuedResetSeq = resetSeq
    await enqueueSessionOp(async () => {
      if (queuedResetSeq !== resetSeq) return
      const reqLoadSeq = ++loadSeq
      const prevGameOptions = asmoFiles.length > 0 ? toPlain(state.gameOptions) : null
      let appliedAsmoBeforeAssets = false
      let backendCommitted = false

      sessionTransitioning = true
      state.busy = true
      state.progressLabel = 'Loading assets...'
      state.statusText = 'Loading...'
      try {
        if (asmoFiles.length > 0) {
          for (const f of asmoFiles) {
            await api().loadAsmoFile(f)
            appliedAsmoBeforeAssets = true
            if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return
          }
        }

        const ov: SessionOverview = await api().loadPaths(toPlain(assetFiles))
        backendCommitted = true
        if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return

        // Stage scene hierarchy, class structures, and full asset metadata off-state before committing
        const [scene, classes, allIds, syncedGameOpts] = await Promise.all([
          api().getSceneHierarchy(),
          api().getClassStructures(),
          api().queryAssets({
            search_text: '',
            filter_mode: 'Include',
            selected_types: [],
            sort_column: null,
            reverse_sort: false
          }),
          api().getGameOptions()
        ])
        if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return

        const map = new Map<number, AssetItemDto>()
        const CHUNK = 5000
        for (let i = 0; i < allIds.length; i += CHUNK) {
          const batch: AssetItemDto[] = await api().getAssetsByIds(allIds.slice(i, i + CHUNK))
          if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return
          for (const item of batch) {
            map.set(item.id, item)
          }
        }
        if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return

        // Commit the entire replacement session atomically and invalidate any in-flight UI queries
        sessionGeneration++
        filterSeq++
        previewSeq++
        dumpSeq++
        state.overview = ov
        state.searchText = ''
        state.filterMode = 'Include'
        state.regexError = null
        state.selectedTypes = ['All']
        state.sortColumn = null
        state.reverseSort = false
        state.selectedAssetIds = new Set()
        state.selectedAnimationClipOrder = []
        state.lastSelectedAssetId = null
        state.lastClickedAssetRowIdx = null
        state.scene = markRaw(scene)
        state.checkedSceneNodeIds = new Set()
        state.selectedSceneNodeId = null
        state.classStructures = markRaw(classes)
        state.selectedClassId = null
        state.assetsById = markRaw(map)
        state.visibleAssetIds = markRaw(allIds)
        state.previewPayload = null
        state.previewLoading = false
        state.dumpText = ''
        state.dumpJson = null
        state.dumpLoading = false
        state.gameOptions = syncedGameOpts

        await refreshLogs()
        if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return
        await updateWindowTitle()
        if (reqLoadSeq !== loadSeq || queuedResetSeq !== resetSeq) return

        const hasWarnings = state.logs.some(l => l.level === 'Warning' || l.level === 'Error')
        state.statusText = `Loaded ${ov.file_count} file(s), ${ov.asset_count} asset(s).${
          hasWarnings ? ' Some warnings occurred — see Console Logger.' : ''
        }`
        if (ov.asset_count > 0) {
          state.leftTab = 'assets'
        }
      } catch (e) {
        if (reqLoadSeq === loadSeq && queuedResetSeq === resetSeq) {
          if (backendCommitted) {
            // Backend already replaced the previous session, but metadata sync failed:
            // clear both backend and frontend so stale Session A IDs can NEVER address Session B!
            sessionGeneration++
            filterSeq++
            previewSeq++
            dumpSeq++
            try {
              await api().clear()
            } catch {
              // ignore clear failure
            }
            applyClearedFrontendState()
            await updateWindowTitle().catch(() => {})
          }
          if (appliedAsmoBeforeAssets && prevGameOptions) {
            try {
              await api().setGameOptions(prevGameOptions)
              state.gameOptions = prevGameOptions
            } catch {
              // ignore rollback error
            }
          }
          state.statusText = `Load failed: ${e}`
          await refreshLogs()
        }
      } finally {
        if (reqLoadSeq === loadSeq) {
          sessionTransitioning = false
          state.busy = false
          state.progressLabel = ''
        }
      }
    })
  }

  async function applyFilterAndSort() {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const reqSeq = ++filterSeq
    const searchAtCall = state.searchText
    state.regexError = null
    try {
      const ids = await api().queryAssets({
        search_text: searchAtCall,
        filter_mode: state.filterMode,
        selected_types: toPlain(state.selectedTypes),
        sort_column: state.sortColumn,
        reverse_sort: state.reverseSort
      })
      if (gen !== sessionGeneration || reqSeq !== filterSeq) return
      state.visibleAssetIds = markRaw(ids)
      const trimmed = searchAtCall.trim()
      if (trimmed && state.searchHistory[0] !== trimmed) {
        state.searchHistory = [trimmed, ...state.searchHistory.filter(x => x !== trimmed)].slice(0, 8)
      }
    } catch (e) {
      if (gen !== sessionGeneration || reqSeq !== filterSeq) return
      state.regexError = String(e)
      state.statusText = `Filter error: ${e}`
    }
  }

  function toggleFilterType(typeName: string) {
    if (typeName === 'All') {
      state.selectedTypes = ['All']
    } else {
      let next = state.selectedTypes.filter(t => t !== 'All')
      if (next.includes(typeName)) {
        next = next.filter(t => t !== typeName)
      } else {
        // Mutual exclusion between MonoBehaviour and MonoBehaviour (Live2D Model)
        if (typeName === 'MonoBehaviour') {
          next = next.filter(t => t !== 'MonoBehaviour (Live2D Model)')
        } else if (typeName === 'MonoBehaviour (Live2D Model)') {
          next = next.filter(t => t !== 'MonoBehaviour')
        }
        next.push(typeName)
      }
      state.selectedTypes = next.length === 0 ? ['All'] : next
    }
    void applyFilterAndSort()
  }

  function sortByColumn(col: SortColumn) {
    if (state.sortColumn === col) {
      state.reverseSort = !state.reverseSort
    } else {
      state.sortColumn = col
      state.reverseSort = false
    }
    state.selectedAssetIds = new Set()
    state.selectedAnimationClipOrder = []
    void applyFilterAndSort()
  }

  function selectAssets(newSet: Set<number>, primaryId: number | null) {
    // Preserve exact user click order for AnimationClips (AssetStudioMod!)
    const prev = state.selectedAssetIds
    const added: number[] = []
    for (const id of newSet) {
      if (!prev.has(id)) added.push(id)
    }
    state.selectedAnimationClipOrder = state.selectedAnimationClipOrder.filter(id => newSet.has(id))
    for (const id of added) {
      const item = state.assetsById.get(id)
      if (item?.type_string === 'AnimationClip') {
        state.selectedAnimationClipOrder.push(id)
      }
    }

    state.selectedAssetIds = newSet
    state.selectedClassId = null

    if (newSet.size > 1) {
      state.statusText = `Selected ${newSet.size} assets.`
    }

    if (primaryId !== null && primaryId !== state.lastSelectedAssetId) {
      state.lastSelectedAssetId = primaryId
      void refreshRightPaneForAsset(primaryId)
    }
  }

  async function refreshRightPaneForAsset(assetId: number) {
    if (state.rightTab === 'preview') {
      await loadPreview(assetId)
    } else {
      await loadDump(assetId)
    }
  }

  async function loadPreview(assetId: number) {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const reqSeq = ++previewSeq
    if (!state.enablePreview) {
      state.previewPayload = null
      state.previewLoading = false
      return
    }
    state.previewLoading = true
    try {
      const payload: PreviewPayload = await api().getAssetPreview(assetId, {
        channels: toPlain(state.textureChannels),
        sprite_keep_orig_size: state.spriteKeepOrigSize,
        sprite_show_border: state.spriteShowBorder,
        sprite_mask_mode: state.spriteMaskMode,
        shader_target: state.shaderTarget
      })
      if (gen !== sessionGeneration || reqSeq !== previewSeq || state.lastSelectedAssetId !== assetId) {
        return
      }
      state.previewPayload = markRaw(payload)
      if (payload.kind === 'Image' && payload.status_hint) {
        state.statusText = payload.status_hint
      } else if (payload.kind === 'Mesh') {
        state.statusText
          = 'Left-Drag: Rotate | Right-Drag: Pan | Wheel: Zoom | \'Ctrl\'+\'W\': Wireframe | \'Ctrl\'+\'S\': Shade | \'Ctrl\'+\'N\': Normals'
      } else if (payload.kind === 'Live2D') {
        state.statusText = 'Can be exported as Live2D Cubism model.'
      } else if (payload.kind === 'None' && payload.message) {
        state.statusText = payload.message
      }
    } catch (e) {
      if (gen !== sessionGeneration || reqSeq !== previewSeq) return
      state.previewPayload = { kind: 'None', message: `Preview failed: ${e}`, info_lines: [] }
      state.statusText = `Preview error: ${e}`
    } finally {
      if (gen === sessionGeneration && reqSeq === previewSeq) {
        state.previewLoading = false
      }
    }
  }

  async function loadDump(assetId: number) {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const reqSeq = ++dumpSeq
    state.dumpLoading = true
    try {
      if (state.useDumpTreeView) {
        const json = await api().getAssetDumpJson(assetId)
        if (gen !== sessionGeneration || reqSeq !== dumpSeq || state.lastSelectedAssetId !== assetId) {
          return
        }
        state.dumpJson = json && typeof json === 'object' ? markRaw(json) : json
      } else {
        const text = await api().getAssetDumpText(assetId)
        if (gen !== sessionGeneration || reqSeq !== dumpSeq || state.lastSelectedAssetId !== assetId) {
          return
        }
        state.dumpText = text
      }
    } catch (e) {
      if (gen !== sessionGeneration || reqSeq !== dumpSeq) return
      state.dumpText = `Dump error: ${e}`
      state.dumpJson = null
    } finally {
      if (gen === sessionGeneration && reqSeq === dumpSeq) {
        state.dumpLoading = false
      }
    }
  }

  function switchRightTab(tab: 'preview' | 'dump') {
    state.rightTab = tab
    if (state.lastSelectedAssetId !== null) {
      void refreshRightPaneForAsset(state.lastSelectedAssetId)
    }
  }

  function selectClassStructure(classId: number) {
    state.selectedClassId = classId
    state.lastSelectedAssetId = null
    state.rightTab = 'preview'
  }

  function toggleSceneNodeCheck(nodeId: number, checked: boolean) {
    const next = new Set(state.checkedSceneNodeIds)
    const walk = (id: number) => {
      if (checked) next.add(id)
      else next.delete(id)
      const node = state.scene.nodes[id]
      if (node) {
        for (const ch of node.children) walk(ch)
      }
    }
    walk(nodeId)
    state.checkedSceneNodeIds = next
    state.statusText = `Selected ${next.size} object(s).`
  }

  function checkAllSceneNodes(checked: boolean) {
    if (!checked) {
      state.checkedSceneNodeIds = new Set()
      state.statusText = 'Selected 0 object(s).'
      return
    }
    const next = new Set<number>()
    for (const n of state.scene.nodes) {
      next.add(n.id)
    }
    state.checkedSceneNodeIds = next
    state.statusText = `Selected ${next.size} object(s).`
  }

  function jumpToAssets(ids: number[]) {
    if (ids.length === 0) return
    state.leftTab = 'assets'
    selectAssets(new Set(ids), ids[0] ?? null)
  }

  function jumpToSceneNode(nodeId: number) {
    state.leftTab = 'scene'
    state.selectedSceneNodeId = nodeId
  }

  // Export Actions (guarded against in-flight session transitions & stale session IDs!)
  async function runExport(scope: 'all' | 'filtered' | 'selected', mode: 'convert' | 'raw' | 'dump' | 'jsondump') {
    if (sessionTransitioning) {
      state.statusText = 'Session is loading; please wait before exporting.'
      return
    }
    const gen = sessionGeneration
    const ids = getScopeIds(scope)
    if (ids.length === 0) {
      state.statusText = 'No assets to export.'
      return
    }
    const dir = await api().openFolder(`Export ${scope} assets (${mode})`, 'export')
    if (!dir || sessionTransitioning || gen !== sessionGeneration) return
    state.busy = true
    state.progressLabel = `Exporting ${ids.length} asset(s)...`
    try {
      const summary: ExportSummary = await api().exportAssets(toPlain(ids), dir, mode)
      if (gen !== sessionGeneration) return
      state.statusText = `Finished exporting: ${summary.exported} exported, ${summary.skipped} skipped, ${summary.failed} failed.`
      if (!isWeb.value && summary.exported > 0 && state.exportOptions?.open_after_export) {
        await api().openPath(dir)
      }
    } catch (e) {
      if (gen === sessionGeneration) state.statusText = `Export failed: ${e}`
    } finally {
      if (gen === sessionGeneration) {
        state.busy = false
        state.progressLabel = ''
      }
    }
  }

  async function runExportXml(scope: 'all' | 'filtered' | 'selected') {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const ids = getScopeIds(scope)
    if (ids.length === 0) return
    const file = await api().saveFile({
      title: 'Export Asset List to XML',
      defaultPath: 'assets.xml',
      filters: [{ name: 'XML File', extensions: ['xml'] }]
    })
    if (!file || sessionTransitioning || gen !== sessionGeneration) return
    try {
      await api().exportAssetsXml(toPlain(ids), file)
      if (gen === sessionGeneration) state.statusText = `Exported ${ids.length} assets to ${file}`
    } catch (e) {
      if (gen === sessionGeneration) state.statusText = `XML export failed: ${e}`
    }
  }

  async function runExportAnimator(asGlb = false) {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const selected = Array.from(state.selectedAssetIds).map(id => state.assetsById.get(id)).filter(Boolean) as AssetItemDto[]
    const animator = selected.find(a => a.type_string === 'Animator')
    if (!animator) {
      state.statusText = 'Select an Animator asset first.'
      return
    }
    const dir = await api().openFolder('Select export folder for Animator', 'export')
    if (!dir || sessionTransitioning || gen !== sessionGeneration) return
    state.busy = true
    state.progressLabel = `Exporting Animator ${animator.name}...`
    try {
      const outPath = await api().exportAnimator(animator.id, toPlain(state.selectedAnimationClipOrder), dir, asGlb)
      if (gen !== sessionGeneration) return
      state.statusText = `Exported Animator to ${outPath}`
      if (!isWeb.value && state.exportOptions?.open_after_export) {
        await api().openPath(dir)
      }
    } catch (e) {
      if (gen === sessionGeneration) state.statusText = `Animator export failed: ${e}`
    } finally {
      if (gen === sessionGeneration) {
        state.busy = false
        state.progressLabel = ''
      }
    }
  }

  async function runExportModel(
    kind: 'allSplit' | 'selectedSplit' | 'selectedSplitAnims' | 'selectedMerge' | 'selectedMergeAnims',
    asGlb = false
  ) {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const checked = Array.from(state.checkedSceneNodeIds)
    const clips = kind.endsWith('Anims') ? toPlain(state.selectedAnimationClipOrder) : []
    const ext = asGlb ? 'glb' : 'fbx'

    if (kind === 'selectedMerge' || kind === 'selectedMergeAnims') {
      if (checked.length === 0) {
        state.statusText = 'Check one or more GameObjects in Scene Hierarchy first.'
        return
      }
      const firstGo = checked.map(id => state.scene.nodes[id]).find(n => n?.game_object_path_id !== null)
      const outFile = await api().saveFile({
        title: `Export Merged Model (.${ext})`,
        defaultPath: `${firstGo?.name || 'Model'} (merge).${ext}`,
        filters: [{ name: asGlb ? 'glTF Binary' : 'FBX Model', extensions: [ext] }]
      })
      if (!outFile || sessionTransitioning || gen !== sessionGeneration) return
      state.busy = true
      state.progressLabel = 'Exporting merged model...'
      try {
        await api().exportSceneMerge(checked, clips, outFile, asGlb)
        if (gen === sessionGeneration) state.statusText = `Exported merged model to ${outFile}`
      } catch (e) {
        if (gen === sessionGeneration) state.statusText = `Model export failed: ${e}`
      } finally {
        if (gen === sessionGeneration) {
          state.busy = false
          state.progressLabel = ''
        }
      }
      return
    }

    const dir = await api().openFolder('Select output folder for 3D models', 'export')
    if (!dir || sessionTransitioning || gen !== sessionGeneration) return
    state.busy = true
    state.progressLabel = 'Exporting 3D models...'
    try {
      const summary: ExportSummary
        = kind === 'allSplit'
          ? await api().exportSceneAllSplit(dir, asGlb)
          : await api().exportSceneSplit(checked, clips, dir, asGlb)
      if (gen !== sessionGeneration) return
      state.statusText = `Exported ${summary.exported} model(s), skipped ${summary.skipped}, failed ${summary.failed}.`
      if (!isWeb.value && summary.exported > 0 && state.exportOptions?.open_after_export) {
        await api().openPath(dir)
      }
    } catch (e) {
      if (gen === sessionGeneration) state.statusText = `Model export failed: ${e}`
    } finally {
      if (gen === sessionGeneration) {
        state.busy = false
        state.progressLabel = ''
      }
    }
  }

  async function runExportLive2D(mode: 'all' | 'selected' | 'selectedWithClips') {
    if (sessionTransitioning) return
    const gen = sessionGeneration
    const dir = await api().openFolder('Select output folder for Live2D Cubism models', 'export')
    if (!dir || sessionTransitioning || gen !== sessionGeneration) return
    const selected = Array.from(state.selectedAssetIds).map(id => state.assetsById.get(id)).filter(Boolean) as AssetItemDto[]
    const mocIds = mode === 'all' ? null : selected.filter(a => a.is_live2d_model).map(a => a.id)
    const clipIds = mode === 'selectedWithClips' ? toPlain(state.selectedAnimationClipOrder) : null
    state.busy = true
    state.progressLabel = 'Exporting Live2D models...'
    try {
      const summary: ExportSummary = await api().exportLive2d(mocIds, clipIds, dir)
      if (gen !== sessionGeneration) return
      state.statusText = `Exported ${summary.exported} Live2D model(s), failed ${summary.failed}.`
      if (!isWeb.value && summary.exported > 0 && state.exportOptions?.open_after_export) {
        await api().openPath(dir)
      }
    } catch (e) {
      if (gen === sessionGeneration) state.statusText = `Live2D export failed: ${e}`
    } finally {
      if (gen === sessionGeneration) {
        state.busy = false
        state.progressLabel = ''
      }
    }
  }

  async function runExportClassStructures() {
    if (sessionTransitioning) {
      state.statusText = 'Session is loading; please wait before exporting.'
      return
    }
    const gen = sessionGeneration
    const dir = await api().openFolder('Select folder to export class structures', 'export')
    if (!dir || sessionTransitioning || gen !== sessionGeneration) return
    try {
      const count = await api().exportClassStructures(dir)
      if (gen !== sessionGeneration) return
      state.statusText = isWeb.value
        ? `Exported ${count} class structure(s) (download started)`
        : `Exported ${count} class structure(s) to ${dir}`
    } catch (e) {
      if (gen === sessionGeneration) state.statusText = `Export class structures failed: ${e}`
    }
  }

  async function runExtract(isFolder: boolean) {
    let inputs: string[] = []
    if (isFolder) {
      const folder = await api().openFolder('Select folder of bundles to extract')
      if (folder) inputs = [folder]
    } else {
      inputs = await api().openFiles({ title: 'Select bundle / web files to extract' })
    }
    if (inputs.length === 0) return
    const outDir = await api().openFolder('Select output folder for extracted files', 'export')
    if (!outDir) return
    state.busy = true
    state.progressLabel = 'Extracting archives...'
    try {
      const count = await api().extractArchives(inputs, outDir, isFolder)
      state.statusText = isWeb.value
        ? `Extracted ${count} file(s) (download started)`
        : `Extracted ${count} file(s) to ${outDir}`
      if (!isWeb.value) {
        await api().openPath(outDir)
      }
    } catch (e) {
      state.statusText = `Extract failed: ${e}`
    } finally {
      state.busy = false
      state.progressLabel = ''
    }
  }

  function getScopeIds(scope: 'all' | 'filtered' | 'selected'): number[] {
    if (scope === 'all') return Array.from(state.assetsById.keys())
    if (scope === 'filtered') return [...state.visibleAssetIds]
    return Array.from(state.selectedAssetIds)
  }

  async function saveStudioOptions(opts: StudioOptions) {
    const plain = toPlain(opts)
    state.studioOptions = { ...plain }
    await api().setStudioOptions(plain)
  }

  async function saveExportOptions(opts: ExportOptions) {
    const plain = toPlain(opts)
    state.exportOptions = JSON.parse(JSON.stringify(plain))
    await api().setExportOptions(plain)
  }

  async function saveGameOptions(opts: GameOptions) {
    await api().setGameOptions(toPlain(opts))
    state.gameOptions = await api().getGameOptions()
  }

  async function selectAssemblyFolder() {
    const dir = await api().openFolder('Select Managed / DummyDll Assembly Folder')
    if (!dir) return
    await api().setAssemblyFolder(dir)
    state.assemblyFolder = dir
    state.statusText = `Loaded assembly folder: ${dir}`
    if (state.lastSelectedAssetId !== null) {
      await refreshRightPaneForAsset(state.lastSelectedAssetId)
    }
  }

  return {
    state,
    appVersion,
    logoUrl,
    isWeb,
    effectiveTheme,
    init,
    applyTheme,
    setColorTheme,
    persistUiSetting,
    refreshLogs,
    resetSession,
    loadPaths,
    applyFilterAndSort,
    toggleFilterType,
    sortByColumn,
    selectAssets,
    refreshRightPaneForAsset,
    loadPreview,
    loadDump,
    switchRightTab,
    selectClassStructure,
    toggleSceneNodeCheck,
    checkAllSceneNodes,
    jumpToAssets,
    jumpToSceneNode,
    runExport,
    runExportXml,
    runExportAnimator,
    runExportModel,
    runExportLive2D,
    runExportClassStructures,
    runExtract,
    saveStudioOptions,
    saveExportOptions,
    saveGameOptions,
    selectAssemblyFolder
  }
}
