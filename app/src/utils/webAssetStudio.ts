import type { AssetStudioApi } from '~/types/assetstudio'

const SETTINGS_STORAGE_KEY = 'assetstudio_rust_web_settings_v1'
export const WEB_DOWNLOAD_TARGET = 'browser download'

interface VirtualFileRecord {
  relPath: string
  file: File
}

interface ExportBundlePayload {
  filename: string
  mimeType: string
  summaryJson: string
  fileCount: number
  buffer: ArrayBuffer
}

interface WorkerResponse {
  id: number
  ok: boolean
  result?: unknown
  error?: string
}

// Minimal non-standard FileSystemEntry types for folder drag-and-drop in browsers
interface WebkitEntry {
  readonly isFile: boolean
  readonly isDirectory: boolean
  readonly name: string
  readonly fullPath: string
}
interface WebkitFileEntry extends WebkitEntry {
  file(success: (file: File) => void, error?: (err: DOMException) => void): void
}
interface WebkitDirectoryReader {
  readEntries(success: (entries: WebkitEntry[]) => void, error?: (err: DOMException) => void): void
}
interface WebkitDirectoryEntry extends WebkitEntry {
  createReader(): WebkitDirectoryReader
}

function loadLocalSettings(): Record<string, unknown> {
  try {
    const raw = window.localStorage.getItem(SETTINGS_STORAGE_KEY)
    if (raw) {
      return JSON.parse(raw) as Record<string, unknown>
    }
  } catch {
    // ignore storage errors
  }
  return {}
}

function saveLocalSettings(data: Record<string, unknown>): void {
  try {
    window.localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(data))
  } catch {
    // ignore storage quota errors
  }
}

function triggerBrowserDownload(filename: string, mimeType: string, buffer: ArrayBuffer): void {
  if (!filename || buffer.byteLength === 0) return
  const blob = new Blob([buffer], { type: mimeType || 'application/octet-stream' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  a.style.display = 'none'
  document.body.appendChild(a)
  a.click()
  a.remove()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

function pickFilesViaInput(opts: {
  accept?: string
  multiple?: boolean
  directory?: boolean
}): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.style.display = 'none'
    if (opts.accept) input.accept = opts.accept
    if (opts.multiple !== false) input.multiple = true
    if (opts.directory) {
      input.setAttribute('webkitdirectory', '')
      input.setAttribute('directory', '')
    }

    let settled = false
    const finish = (files: File[]) => {
      if (settled) return
      settled = true
      window.removeEventListener('focus', onFocus)
      input.remove()
      resolve(files)
    }

    const onFocus = () => {
      setTimeout(() => {
        if (!settled) finish(Array.from(input.files ?? []))
      }, 350)
    }

    input.addEventListener('change', () => {
      finish(Array.from(input.files ?? []))
    })
    input.addEventListener('cancel', () => {
      finish([])
    })

    document.body.appendChild(input)
    window.addEventListener('focus', onFocus)
    input.click()
  })
}

async function readWebkitEntry(entry: WebkitEntry, prefix: string, out: VirtualFileRecord[]): Promise<void> {
  if (entry.isFile) {
    const file = await new Promise<File | null>((resolve) => {
      ;(entry as WebkitFileEntry).file(f => resolve(f), () => resolve(null))
    })
    if (file) {
      const relPath = prefix ? `${prefix}/${file.name}` : file.name
      out.push({ relPath, file })
    }
    return
  }
  if (entry.isDirectory) {
    const reader = (entry as WebkitDirectoryEntry).createReader()
    const nextPrefix = prefix ? `${prefix}/${entry.name}` : entry.name
    while (true) {
      const batch = await new Promise<WebkitEntry[]>((resolve) => {
        reader.readEntries(entries => resolve(entries), () => resolve([]))
      })
      if (batch.length === 0) break
      for (const child of batch) {
        await readWebkitEntry(child, nextPrefix, out)
      }
    }
  }
}

export function createWebAssetStudioApi(baseURL: string): AssetStudioApi {
  const normalizedBase = baseURL.endsWith('/') ? baseURL : `${baseURL}/`
  const originBase = new URL(normalizedBase, window.location.origin).href
  const wasmJsUrl = new URL('wasm/assetstudio_wasm.js', originBase).href
  const wasmBinaryUrl = new URL('wasm/assetstudio_wasm_bg.wasm', originBase).href

  const worker = new Worker(new URL('../workers/assetStudio.worker.ts', import.meta.url), {
    type: 'module'
  })

  let nextRpcId = 1
  const pending = new Map<number, { resolve: (v: unknown) => void, reject: (err: Error) => void }>()

  worker.onmessage = (event: MessageEvent<WorkerResponse>) => {
    const msg = event.data
    const entry = pending.get(msg.id)
    if (!entry) return
    pending.delete(msg.id)
    if (msg.ok) {
      entry.resolve(msg.result)
    } else {
      entry.reject(new Error(msg.error || 'WebAssembly worker error'))
    }
  }

  worker.onerror = (err) => {
    const error = new Error(err.message || 'WebAssembly worker crashed')
    for (const [, p] of pending) {
      p.reject(error)
    }
    pending.clear()
  }

  function rpc<T>(method: string, args: unknown[] = [], transfer: Transferable[] = []): Promise<T> {
    const id = nextRpcId++
    return new Promise<T>((resolve, reject) => {
      pending.set(id, { resolve: resolve as (v: unknown) => void, reject })
      if (transfer.length > 0) {
        worker.postMessage({ id, method, args }, transfer)
      } else {
        worker.postMessage({ id, method, args })
      }
    })
  }

  let initPromise: Promise<void> | null = null
  function ensureReady(): Promise<void> {
    if (!initPromise) {
      const saved = loadLocalSettings()
      initPromise = rpc('init', [
        {
          wasmJsUrl,
          wasmBinaryUrl,
          studioOptions: saved.studioOptions,
          exportOptions: saved.exportOptions
        }
      ]).then(() => undefined)
    }
    return initPromise
  }

  async function callEngine<T>(method: string, args: unknown[] = [], transfer: Transferable[] = []): Promise<T> {
    await ensureReady()
    return rpc<T>(method, args, transfer)
  }

  // Virtual file / folder registry so existing path-based UI flows work unchanged in browsers
  let virtualSeq = 1
  const virtualStore = new Map<string, { seq: number, records: VirtualFileRecord[] }>()
  const virtualLabels = new Map<string, string>()

  function registerFile(file: File, relPath?: string): string {
    const name = relPath || file.webkitRelativePath || file.name
    const seq = virtualSeq++
    const key = `web-file://${seq}/${name}`
    virtualStore.set(key, { seq, records: [{ relPath: name, file }] })
    virtualLabels.set(key, name)
    return key
  }

  function registerFolder(files: VirtualFileRecord[], folderLabel: string): string {
    const seq = virtualSeq++
    const key = `web-folder://${seq}/${folderLabel}`
    virtualStore.set(key, { seq, records: files })
    virtualLabels.set(key, folderLabel)
    return key
  }

  function resolveVirtualRecords(keys: string[]): VirtualFileRecord[] {
    const records: VirtualFileRecord[] = []
    for (const k of keys) {
      const found = virtualStore.get(k)
      if (found) {
        records.push(...found.records)
      }
    }
    return records
  }

  function releaseVirtualKeys(keys: string[]): void {
    for (const k of keys) {
      virtualStore.delete(k)
      virtualLabels.delete(k)
    }
  }

  function pruneVirtualStoreBefore(seqLimit: number): void {
    for (const [k, entry] of virtualStore.entries()) {
      if (entry.seq < seqLimit) {
        virtualStore.delete(k)
        virtualLabels.delete(k)
      }
    }
  }

  // Serialize multi-message streaming transfers so concurrent calls never interleave begin/push/finish
  let streamQueue: Promise<void> = Promise.resolve()
  function runSerializedStream<T>(fn: () => Promise<T>): Promise<T> {
    const prev = streamQueue
    let release!: () => void
    streamQueue = new Promise<void>((resolve) => {
      release = resolve
    })
    return prev.then(fn).finally(() => release())
  }

  // Stream files to the Web Worker in bounded batches (<= 16 MiB or 32 files per transfer),
  // detaching each ArrayBuffer immediately so the main thread never holds the entire folder in RAM.
  const MAX_BATCH_BYTES = 16 * 1024 * 1024
  const MAX_BATCH_FILES = 32

  async function streamRecordsToWorker(pushMethod: string, records: VirtualFileRecord[]): Promise<void> {
    let batch: Array<{ name: string, buffer: ArrayBuffer }> = []
    let transfer: Transferable[] = []
    let batchBytes = 0

    const flush = async () => {
      if (batch.length === 0) return
      const curBatch = batch
      const curTransfer = transfer
      batch = []
      transfer = []
      batchBytes = 0
      await callEngine(pushMethod, [curBatch], curTransfer)
    }

    for (const rec of records) {
      const buffer = await rec.file.arrayBuffer()
      batch.push({ name: rec.relPath, buffer })
      transfer.push(buffer)
      batchBytes += buffer.byteLength
      if (batchBytes >= MAX_BATCH_BYTES || batch.length >= MAX_BATCH_FILES) {
        await flush()
      }
    }
    await flush()
  }

  return {
    isWeb: true,

    getPathForFile: (file: File): string => registerFile(file),

    registerDroppedTransfer: async (dataTransfer: DataTransfer): Promise<string[]> => {
      const items = dataTransfer.items
      const keys: string[] = []
      if (items && items.length > 0) {
        const entries: WebkitEntry[] = []
        for (let i = 0; i < items.length; i++) {
          const item = items[i]
          const maybeGetEntry = item as DataTransferItem & { webkitGetAsEntry?: () => WebkitEntry | null }
          const entry = typeof maybeGetEntry?.webkitGetAsEntry === 'function' ? maybeGetEntry.webkitGetAsEntry() : null
          if (entry) entries.push(entry)
        }
        if (entries.length > 0) {
          const collected: VirtualFileRecord[] = []
          for (const entry of entries) {
            await readWebkitEntry(entry, '', collected)
          }
          for (const rec of collected) {
            keys.push(registerFile(rec.file, rec.relPath))
          }
          return keys
        }
      }

      const files = dataTransfer.files
      for (let i = 0; i < files.length; i++) {
        const f = files[i]
        if (f) keys.push(registerFile(f))
      }
      return keys
    },

    openFiles: async (opts) => {
      let accept: string | undefined
      if (opts?.filters?.length) {
        const exts = opts.filters.flatMap(f => f.extensions).filter(e => e && e !== '*')
        if (exts.length > 0) {
          accept = exts.map(e => `.${e.replace(/^\./, '')}`).join(',')
        }
      }
      const files = await pickFilesViaInput({
        accept,
        multiple: opts?.multi !== false,
        directory: false
      })
      return files.map(f => registerFile(f))
    },

    openFolder: async (_title, mode) => {
      if (mode === 'export') {
        return WEB_DOWNLOAD_TARGET
      }
      const files = await pickFilesViaInput({
        multiple: true,
        directory: true
      })
      if (files.length === 0) return null
      const firstRel = files[0]?.webkitRelativePath || ''
      const folderName = firstRel.includes('/') ? firstRel.split('/')[0] || 'Folder' : `${files.length} files`
      const records: VirtualFileRecord[] = files.map(f => ({
        relPath: f.webkitRelativePath || f.name,
        file: f
      }))
      return registerFolder(records, `${folderName} (${files.length} files)`)
    },

    saveFile: async (opts) => {
      return opts.defaultPath || 'export.bin'
    },

    openPath: async () => {
      // Browser handles downloaded files natively
    },

    showItemInFolder: async () => {
      // Not available in browser sandbox
    },

    copyText: async (text: string) => {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text)
        return
      }
      const ta = document.createElement('textarea')
      ta.value = text
      ta.style.position = 'fixed'
      ta.style.opacity = '0'
      document.body.appendChild(ta)
      ta.select()
      document.execCommand('copy')
      ta.remove()
    },

    setTitle: async (title: string) => {
      document.title = title
    },

    quit: async () => {
      // Not applicable in browser tab
    },

    loadSettings: async () => loadLocalSettings(),

    saveSettings: async (patch: Record<string, unknown>) => {
      const cur = loadLocalSettings()
      const merged = { ...cur, ...patch }
      saveLocalSettings(merged)
      return merged
    },

    loadPaths: async (paths: string[]) => {
      const records = resolveVirtualRecords(paths)
      if (records.length === 0) {
        throw new Error('No files selected.')
      }
      return runSerializedStream(async () => {
        try {
          await callEngine('beginLoad')
          await streamRecordsToWorker('pushLoadBatch', records)
          return await callEngine('finishLoad')
        } finally {
          releaseVirtualKeys(paths)
        }
      })
    },

    clear: () => {
      const clearBeforeSeq = virtualSeq
      return runSerializedStream(async () => {
        await callEngine('clear')
        pruneVirtualStoreBefore(clearBeforeSeq)
      })
    },
    getOverview: () => callEngine('getOverview'),
    queryAssets: (query: unknown) => callEngine<number[]>('queryAssets', [query]),
    getAssetsByIds: (ids: number[]) => callEngine('getAssetsByIds', [ids]),
    getSceneHierarchy: () => callEngine('getSceneHierarchy'),
    getClassStructures: () => callEngine('getClassStructures'),
    getAssetPreview: (assetId: number, opts?: unknown) => callEngine('getAssetPreview', [assetId, opts ?? {}]),
    getAssetDumpText: (assetId: number) => callEngine<string>('getAssetDumpText', [assetId]),
    getAssetDumpJson: (assetId: number) => callEngine('getAssetDumpJson', [assetId]),

    getStudioOptions: () => callEngine('getStudioOptions'),
    setStudioOptions: async (opts: unknown) => {
      await callEngine('setStudioOptions', [opts])
      const cur = loadLocalSettings()
      saveLocalSettings({ ...cur, studioOptions: opts })
    },

    getExportOptions: () => callEngine('getExportOptions'),
    setExportOptions: async (opts: unknown) => {
      await callEngine('setExportOptions', [opts])
      const cur = loadLocalSettings()
      saveLocalSettings({ ...cur, exportOptions: opts })
    },

    getGameOptions: () => callEngine('getGameOptions'),
    setGameOptions: (opts: unknown) => callEngine('setGameOptions', [opts]),

    loadAsmoFile: async (filePath: string) => {
      const records = resolveVirtualRecords([filePath])
      const first = records[0]
      if (!first) {
        throw new Error(`Unable to read .asmo file: ${filePath}`)
      }
      try {
        const buffer = await first.file.arrayBuffer()
        return await callEngine('loadAsmoBytes', [buffer], [buffer])
      } finally {
        releaseVirtualKeys([filePath])
      }
    },

    saveAsmoFile: async (filePath: string) => {
      const buffer = await callEngine<ArrayBuffer>('saveAsmoBytes')
      const filename = filePath.split(/[\\/]/).pop() || 'GameOptions.asmo'
      triggerBrowserDownload(filename, 'application/octet-stream', buffer)
    },

    setAssemblyFolder: async (dir: string | null) => {
      const allRecords = dir ? resolveVirtualRecords([dir]) : []
      const label = dir ? (virtualLabels.get(dir) || dir) : null
      await runSerializedStream(async () => {
        try {
          if (!dir) {
            await callEngine('finishAssemblies', [null])
            return
          }
          const dllRecords = allRecords.filter(r => r.relPath.toLowerCase().endsWith('.dll'))
          if (dllRecords.length === 0) {
            await callEngine('finishAssemblies', [null])
            return
          }
          await callEngine('beginAssemblies')
          await streamRecordsToWorker('pushAssemblyBatch', dllRecords)
          await callEngine('finishAssemblies', [label])
        } finally {
          if (dir) releaseVirtualKeys([dir])
        }
      })
    },

    getAssemblyFolder: () => callEngine<string | null>('getAssemblyFolder'),

    exportAssets: async (ids: number[], _outputDir: string, mode: string) => {
      const bundle = await callEngine<ExportBundlePayload>('exportAssets', [ids, mode])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      return JSON.parse(bundle.summaryJson)
    },

    exportAssetsXml: async (ids: number[], xmlPath: string) => {
      const filename = xmlPath.split(/[\\/]/).pop() || 'assets.xml'
      const bundle = await callEngine<ExportBundlePayload>('exportAssetsXml', [ids, filename])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
    },

    exportAnimator: async (animatorId: number, clipIds: number[], _outputDir: string, asGlb: boolean) => {
      const bundle = await callEngine<ExportBundlePayload>('exportAnimator', [animatorId, clipIds, asGlb])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      return bundle.filename || (JSON.parse(bundle.summaryJson) as string)
    },

    exportSceneSplit: async (nodeIds: number[], clipIds: number[], _outputDir: string, asGlb: boolean) => {
      const bundle = await callEngine<ExportBundlePayload>('exportSceneSplit', [nodeIds, clipIds, asGlb])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      return JSON.parse(bundle.summaryJson)
    },

    exportSceneAllSplit: async (_outputDir: string, asGlb: boolean) => {
      const bundle = await callEngine<ExportBundlePayload>('exportSceneAllSplit', [asGlb])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      return JSON.parse(bundle.summaryJson)
    },

    exportSceneMerge: async (nodeIds: number[], clipIds: number[], outputFile: string, asGlb: boolean) => {
      const filename = outputFile.split(/[\\/]/).pop() || `Model (merge).${asGlb ? 'glb' : 'fbx'}`
      const bundle = await callEngine<ExportBundlePayload>('exportSceneMerge', [nodeIds, clipIds, filename, asGlb])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
    },

    exportLive2d: async (mocIds: number[] | null, clipIds: number[] | null, _outputDir: string) => {
      const bundle = await callEngine<ExportBundlePayload>('exportLive2d', [mocIds, clipIds])
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      return JSON.parse(bundle.summaryJson)
    },

    exportClassStructures: async (_outputDir: string) => {
      const bundle = await callEngine<ExportBundlePayload>('exportClassStructures')
      triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      return Number(bundle.summaryJson) || bundle.fileCount
    },

    extractArchives: async (inputPaths: string[], _outputDir: string, isFolder: boolean) => {
      const records = resolveVirtualRecords(inputPaths)
      const bundle = await runSerializedStream(async () => {
        try {
          await callEngine('beginExtract')
          await streamRecordsToWorker('pushExtractBatch', records)
          return await callEngine<ExportBundlePayload>('finishExtract', [isFolder])
        } finally {
          releaseVirtualKeys(inputPaths)
        }
      })
      if (bundle.fileCount > 0) {
        triggerBrowserDownload(bundle.filename, bundle.mimeType, bundle.buffer)
      }
      let extracted = bundle.fileCount
      let failed = 0
      let errors: string[] = []
      try {
        const parsed = JSON.parse(bundle.summaryJson) as
          | number
          | { extracted?: number, failed?: number, errors?: string[] }
        if (typeof parsed === 'number') {
          extracted = parsed
        } else if (parsed && typeof parsed === 'object') {
          extracted = parsed.extracted ?? bundle.fileCount
          failed = parsed.failed ?? 0
          errors = Array.isArray(parsed.errors) ? parsed.errors : []
        }
      } catch {
        extracted = Number(bundle.summaryJson) || bundle.fileCount
      }
      if (failed > 0 || errors.length > 0) {
        throw new Error(
          `Extracted ${extracted} file(s), but ${failed || errors.length} archive error(s) occurred: ${errors.join('; ')}`
        )
      }
      return extracted
    },

    getLogs: () => callEngine('getLogs'),
    clearLogs: () => callEngine('clearLogs')
  }
}
