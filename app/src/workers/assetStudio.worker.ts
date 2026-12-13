import { parseLosslessJson } from '../utils/losslessJson'

interface WasmExportBundle {
  readonly filename: string
  readonly mime_type: string
  readonly summary_json: string
  readonly file_count: number
  take_bytes(): Uint8Array
  free(): void
}

interface WasmAssetStudioEngine {
  begin_load(): void
  push_load_file(name: string, data: Uint8Array): void
  finish_load(): string
  clear(): void
  get_overview(): string
  query_assets(queryJson: string): Uint32Array
  get_assets_by_ids(ids: Uint32Array): string
  get_scene_hierarchy(): string
  get_class_structures(): string
  get_asset_preview(assetId: number, optsJson: string): string
  get_asset_dump_text(assetId: number): string
  get_asset_dump_json(assetId: number): string
  get_studio_options(): string
  set_studio_options(json: string): void
  get_export_options(): string
  set_export_options(json: string): void
  get_game_options(): string
  set_game_options(json: string): void
  load_asmo_bytes(data: Uint8Array): string
  save_asmo_bytes(): Uint8Array
  begin_assemblies(): void
  push_assembly_file(name: string, data: Uint8Array): void
  finish_assemblies(label: string | undefined): void
  clear_assemblies(): void
  get_assembly_folder(): string | undefined
  export_assets(ids: Uint32Array, mode: string): WasmExportBundle
  export_assets_xml(ids: Uint32Array, filename: string): WasmExportBundle
  export_animator(animatorId: number, clipIds: Uint32Array, asGlb: boolean): WasmExportBundle
  export_scene_split(nodeIds: Uint32Array, clipIds: Uint32Array, asGlb: boolean): WasmExportBundle
  export_scene_all_split(asGlb: boolean): WasmExportBundle
  export_scene_merge(nodeIds: Uint32Array, clipIds: Uint32Array, filename: string, asGlb: boolean): WasmExportBundle
  export_live2d(mocIds: Uint32Array | undefined, clipIds: Uint32Array | undefined): WasmExportBundle
  export_class_structures(): WasmExportBundle
  begin_extract(): void
  push_extract_file(name: string, data: Uint8Array): void
  finish_extract(is_folder?: boolean): WasmExportBundle
  get_logs(): string
  clear_logs(): void
}

interface WasmModule {
  default: (input?: { module_or_path: string } | string) => Promise<unknown>
  WasmAssetStudioEngine: new () => WasmAssetStudioEngine
}

interface WorkerRequest {
  id: number
  method: string
  args: unknown[]
}

interface NamedBuffer {
  name: string
  buffer: ArrayBuffer
}

interface ExportBundlePayload {
  filename: string
  mimeType: string
  summaryJson: string
  fileCount: number
  buffer: ArrayBuffer
}

let engine: WasmAssetStudioEngine | null = null

function requireEngine(): WasmAssetStudioEngine {
  if (!engine) {
    throw new Error('AssetStudio WASM engine is not initialized yet.')
  }
  return engine
}

function unwrapBundle(bundle: WasmExportBundle): { payload: ExportBundlePayload, transfer: Transferable[] } {
  try {
    const filename = bundle.filename
    const mimeType = bundle.mime_type
    const summaryJson = bundle.summary_json
    const fileCount = bundle.file_count
    const raw = bundle.take_bytes()
    // Ensure a standalone tightly-sized ArrayBuffer for zero-copy transfer
    const copy = new Uint8Array(raw.byteLength)
    copy.set(raw)
    return {
      payload: {
        filename,
        mimeType,
        summaryJson,
        fileCount,
        buffer: copy.buffer
      },
      transfer: [copy.buffer]
    }
  } finally {
    bundle.free()
  }
}

async function handleRequest(method: string, args: unknown[]): Promise<{ result: unknown, transfer?: Transferable[] }> {
  if (method === 'init') {
    if (!engine) {
      const { wasmJsUrl, wasmBinaryUrl, studioOptions, exportOptions } = args[0] as {
        wasmJsUrl: string
        wasmBinaryUrl: string
        studioOptions?: Record<string, unknown>
        exportOptions?: Record<string, unknown>
      }
      const mod = (await import(/* @vite-ignore */ wasmJsUrl)) as WasmModule
      await mod.default({ module_or_path: wasmBinaryUrl })
      engine = new mod.WasmAssetStudioEngine()
      if (studioOptions) {
        try {
          engine.set_studio_options(JSON.stringify(studioOptions))
        } catch {
          // ignore stale persisted options
        }
      }
      if (exportOptions) {
        try {
          engine.set_export_options(JSON.stringify(exportOptions))
        } catch {
          // ignore stale persisted options
        }
      }
    }
    return { result: true }
  }

  const eng = requireEngine()

  switch (method) {
    case 'beginLoad': {
      eng.begin_load()
      return { result: undefined }
    }
    case 'pushLoadBatch': {
      const files = args[0] as NamedBuffer[]
      for (const f of files) {
        eng.push_load_file(f.name, new Uint8Array(f.buffer))
      }
      return { result: undefined }
    }
    case 'finishLoad': {
      return { result: JSON.parse(eng.finish_load()) }
    }
    case 'loadFiles': {
      const files = args[0] as NamedBuffer[]
      eng.begin_load()
      for (const f of files) {
        eng.push_load_file(f.name, new Uint8Array(f.buffer))
      }
      return { result: JSON.parse(eng.finish_load()) }
    }
    case 'clear': {
      eng.clear()
      return { result: undefined }
    }
    case 'getOverview': {
      return { result: JSON.parse(eng.get_overview()) }
    }
    case 'queryAssets': {
      const ids = eng.query_assets(JSON.stringify(args[0]))
      return { result: Array.from(ids) }
    }
    case 'getAssetsByIds': {
      const ids = new Uint32Array(args[0] as number[])
      return { result: JSON.parse(eng.get_assets_by_ids(ids)) }
    }
    case 'getSceneHierarchy': {
      return { result: JSON.parse(eng.get_scene_hierarchy()) }
    }
    case 'getClassStructures': {
      return { result: JSON.parse(eng.get_class_structures()) }
    }
    case 'getAssetPreview': {
      const assetId = args[0] as number
      const opts = args[1] ?? {}
      return { result: JSON.parse(eng.get_asset_preview(assetId, JSON.stringify(opts))) }
    }
    case 'getAssetDumpText': {
      return { result: eng.get_asset_dump_text(args[0] as number) }
    }
    case 'getAssetDumpJson': {
      return { result: parseLosslessJson(eng.get_asset_dump_json(args[0] as number)) }
    }
    case 'getStudioOptions': {
      return { result: JSON.parse(eng.get_studio_options()) }
    }
    case 'setStudioOptions': {
      eng.set_studio_options(JSON.stringify(args[0]))
      return { result: undefined }
    }
    case 'getExportOptions': {
      return { result: JSON.parse(eng.get_export_options()) }
    }
    case 'setExportOptions': {
      eng.set_export_options(JSON.stringify(args[0]))
      return { result: undefined }
    }
    case 'getGameOptions': {
      return { result: JSON.parse(eng.get_game_options()) }
    }
    case 'setGameOptions': {
      eng.set_game_options(JSON.stringify(args[0]))
      return { result: undefined }
    }
    case 'loadAsmoBytes': {
      const buf = args[0] as ArrayBuffer
      return { result: JSON.parse(eng.load_asmo_bytes(new Uint8Array(buf))) }
    }
    case 'saveAsmoBytes': {
      const raw = eng.save_asmo_bytes()
      const copy = new Uint8Array(raw.byteLength)
      copy.set(raw)
      return { result: copy.buffer, transfer: [copy.buffer] }
    }
    case 'beginAssemblies': {
      eng.begin_assemblies()
      return { result: undefined }
    }
    case 'pushAssemblyBatch': {
      const files = args[0] as NamedBuffer[]
      for (const f of files) {
        eng.push_assembly_file(f.name, new Uint8Array(f.buffer))
      }
      return { result: undefined }
    }
    case 'finishAssemblies': {
      const label = args[0] as string | null
      if (!label) {
        eng.clear_assemblies()
      } else {
        eng.finish_assemblies(label)
      }
      return { result: undefined }
    }
    case 'setAssemblies': {
      const { label, files } = args[0] as { label: string | null, files: NamedBuffer[] }
      if (!label || files.length === 0) {
        eng.clear_assemblies()
        return { result: undefined }
      }
      eng.begin_assemblies()
      for (const f of files) {
        eng.push_assembly_file(f.name, new Uint8Array(f.buffer))
      }
      eng.finish_assemblies(label)
      return { result: undefined }
    }
    case 'getAssemblyFolder': {
      return { result: eng.get_assembly_folder() ?? null }
    }
    case 'exportAssets': {
      const ids = new Uint32Array(args[0] as number[])
      const mode = args[1] as string
      const { payload, transfer } = unwrapBundle(eng.export_assets(ids, mode))
      return { result: payload, transfer }
    }
    case 'exportAssetsXml': {
      const ids = new Uint32Array(args[0] as number[])
      const filename = args[1] as string
      const { payload, transfer } = unwrapBundle(eng.export_assets_xml(ids, filename))
      return { result: payload, transfer }
    }
    case 'exportAnimator': {
      const animatorId = args[0] as number
      const clipIds = new Uint32Array(args[1] as number[])
      const asGlb = Boolean(args[2])
      const { payload, transfer } = unwrapBundle(eng.export_animator(animatorId, clipIds, asGlb))
      return { result: payload, transfer }
    }
    case 'exportSceneSplit': {
      const nodeIds = new Uint32Array(args[0] as number[])
      const clipIds = new Uint32Array(args[1] as number[])
      const asGlb = Boolean(args[2])
      const { payload, transfer } = unwrapBundle(eng.export_scene_split(nodeIds, clipIds, asGlb))
      return { result: payload, transfer }
    }
    case 'exportSceneAllSplit': {
      const asGlb = Boolean(args[0])
      const { payload, transfer } = unwrapBundle(eng.export_scene_all_split(asGlb))
      return { result: payload, transfer }
    }
    case 'exportSceneMerge': {
      const nodeIds = new Uint32Array(args[0] as number[])
      const clipIds = new Uint32Array(args[1] as number[])
      const filename = args[2] as string
      const asGlb = Boolean(args[3])
      const { payload, transfer } = unwrapBundle(eng.export_scene_merge(nodeIds, clipIds, filename, asGlb))
      return { result: payload, transfer }
    }
    case 'exportLive2d': {
      const mocIds = args[0] ? new Uint32Array(args[0] as number[]) : undefined
      const clipIds = args[1] ? new Uint32Array(args[1] as number[]) : undefined
      const { payload, transfer } = unwrapBundle(eng.export_live2d(mocIds, clipIds))
      return { result: payload, transfer }
    }
    case 'exportClassStructures': {
      const { payload, transfer } = unwrapBundle(eng.export_class_structures())
      return { result: payload, transfer }
    }
    case 'beginExtract': {
      eng.begin_extract()
      return { result: undefined }
    }
    case 'pushExtractBatch': {
      const files = args[0] as NamedBuffer[]
      for (const f of files) {
        eng.push_extract_file(f.name, new Uint8Array(f.buffer))
      }
      return { result: undefined }
    }
    case 'finishExtract': {
      const isFolder = args[0] !== undefined ? Boolean(args[0]) : false
      const { payload, transfer } = unwrapBundle(eng.finish_extract(isFolder))
      return { result: payload, transfer }
    }
    case 'extractArchives': {
      const files = args[0] as NamedBuffer[]
      const isFolder = args[1] !== undefined ? Boolean(args[1]) : false
      eng.begin_extract()
      for (const f of files) {
        eng.push_extract_file(f.name, new Uint8Array(f.buffer))
      }
      const { payload, transfer } = unwrapBundle(eng.finish_extract(isFolder))
      return { result: payload, transfer }
    }
    case 'getLogs': {
      return { result: JSON.parse(eng.get_logs()) }
    }
    case 'clearLogs': {
      eng.clear_logs()
      return { result: undefined }
    }
    default:
      throw new Error(`Unknown worker method: ${method}`)
  }
}

self.onmessage = async (event: MessageEvent<WorkerRequest>) => {
  const { id, method, args } = event.data
  try {
    const { result, transfer } = await handleRequest(method, args)
    if (transfer && transfer.length > 0) {
      self.postMessage({ id, ok: true, result }, transfer)
    } else {
      self.postMessage({ id, ok: true, result })
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    self.postMessage({ id, ok: false, error: message })
  }
}
