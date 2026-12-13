import { app, BrowserWindow, dialog, ipcMain, Menu, nativeImage, protocol, net, shell, clipboard } from 'electron'
import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseLosslessJson } from '../src/utils/losslessJson.js'

// Register privileged custom scheme for serving Nuxt SPA static output cleanly in Electron
protocol.registerSchemesAsPrivileged([
  {
    scheme: 'app',
    privileges: {
      standard: true,
      secure: true,
      supportFetchAPI: true,
      corsEnabled: true,
      stream: true
    }
  }
])

interface NativeEngine {
  loadPaths(paths: string[]): Promise<string>
  clear(): Promise<void>
  getOverview(): string
  queryAssets(queryJson: string): Promise<number[]>
  getAssetsByIds(ids: number[]): string
  getSceneHierarchy(): string
  getClassStructures(): string
  getAssetPreview(assetId: number, optsJson: string): Promise<string>
  getAssetDumpText(assetId: number): Promise<string>
  getAssetDumpJson(assetId: number): Promise<string>
  getStudioOptions(): string
  setStudioOptions(json: string): Promise<void>
  getExportOptions(): string
  setExportOptions(json: string): Promise<void>
  getGameOptions(): string
  setGameOptions(json: string): Promise<void>
  loadAsmoFile(filePath: string): Promise<string>
  saveAsmoFile(filePath: string): Promise<void>
  setAssemblyFolder(dir: string | null): void
  getAssemblyFolder(): string | null
  exportAssets(ids: number[], outputDir: string, mode: string): Promise<string>
  exportAssetsXml(ids: number[], xmlPath: string, overwrite?: boolean): Promise<void>
  exportAnimator(animatorId: number, clipIds: number[], outputDir: string, asGlb: boolean): Promise<string>
  exportSceneSplit(nodeIds: number[], clipIds: number[], outputDir: string, asGlb: boolean): Promise<string>
  exportSceneAllSplit(outputDir: string, asGlb: boolean): Promise<string>
  exportSceneMerge(nodeIds: number[], clipIds: number[], outputFile: string, asGlb: boolean, overwrite?: boolean): Promise<void>
  exportLive2d(mocIds: number[] | null, clipIds: number[] | null, outputDir: string): Promise<string>
  exportClassStructures(outputDir: string): Promise<number>
  extractArchives(inputPaths: string[], outputDir: string, isFolder: boolean): Promise<number>
  getLogs(): string
  clearLogs(): void
}

function loadNativeAddon(): { AssetStudioEngine: new () => NativeEngine } {
  const candidates = [
    path.join(__dirname, '..', 'native', 'assetstudio_napi.node'),
    path.join(process.resourcesPath || '', 'native', 'assetstudio_napi.node'),
    path.join(process.cwd(), 'native', 'assetstudio_napi.node')
  ]
  for (const p of candidates) {
    if (fs.existsSync(p)) {
      // eslint-disable-next-line @typescript-eslint/no-require-imports
      return require(p)
    }
  }
  throw new Error(
    `Could not find assetstudio_napi.node. Searched:\n${candidates.join('\n')}\nRun "npm run build:native" from repo root.`
  )
}

const native = loadNativeAddon()
const engine = new native.AssetStudioEngine()

let mainWindow: BrowserWindow | null = null

function getSettingsPath(): string {
  return path.join(app.getPath('userData'), 'assetstudio_rust_settings.json')
}

function loadPersistedSettings(): Record<string, unknown> {
  try {
    const p = getSettingsPath()
    if (fs.existsSync(p)) {
      return JSON.parse(fs.readFileSync(p, 'utf8'))
    }
  } catch {
    // ignore corrupt settings
  }
  return {}
}

function savePersistedSettings(data: Record<string, unknown>): void {
  try {
    fs.writeFileSync(getSettingsPath(), JSON.stringify(data, null, 2), 'utf8')
  } catch {
    // ignore write failure
  }
}

function registerAppProtocol(): void {
  const publicDir = path.resolve(__dirname, '..', '.output', 'public')
  protocol.handle('app', (request) => {
    const url = new URL(request.url)
    let relPath = decodeURIComponent(url.pathname)
    if (relPath === '/' || relPath === '') {
      relPath = '/index.html'
    }
    let fullPath = path.join(publicDir, relPath)
    if (!fullPath.startsWith(publicDir) || !fs.existsSync(fullPath) || fs.statSync(fullPath).isDirectory()) {
      fullPath = path.join(publicDir, 'index.html')
    }
    return net.fetch(pathToFileURL(fullPath).toString())
  })
}

function resolveExistingPath(candidates: string[]): string | undefined {
  return candidates.find(p => fs.existsSync(p))
}

function resolveWindowIconPath(): string | undefined {
  return resolveExistingPath([
    path.join(__dirname, '..', '.output', 'public', 'icon-512.png'),
    path.join(__dirname, '..', 'public', 'icon-512.png'),
    path.join(__dirname, '..', 'build', 'icon.png')
  ])
}

function resolveMacDockIconPath(): string | undefined {
  return resolveExistingPath([
    path.join(__dirname, '..', 'build', 'icon-mac.png'),
    path.join(__dirname, '..', '.output', 'public', 'icon-512.png'),
    path.join(__dirname, '..', 'public', 'icon-512.png')
  ])
}

function createWindow(): void {
  const iconPath = resolveWindowIconPath()
  const windowIcon = iconPath ? nativeImage.createFromPath(iconPath) : undefined

  mainWindow = new BrowserWindow({
    width: 1280,
    height: 760,
    minWidth: 640,
    minHeight: 420,
    title: `AssetStudioRust v${app.getVersion()}`,
    icon: windowIcon && !windowIcon.isEmpty() ? windowIcon : undefined,
    backgroundColor: '#f3f4f6',
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false
    }
  })

  if (process.platform === 'darwin') {
    const template: Electron.MenuItemConstructorOptions[] = [
      { role: 'appMenu' },
      { role: 'editMenu' },
      {
        label: 'View',
        submenu: [{ role: 'reload' }, { role: 'toggleDevTools' }, { role: 'togglefullscreen' }]
      },
      { role: 'windowMenu' }
    ]
    Menu.setApplicationMenu(Menu.buildFromTemplate(template))
  } else {
    Menu.setApplicationMenu(null)
  }

  const devUrl = process.env.NUXT_DEV_SERVER_URL
  if (devUrl) {
    mainWindow.loadURL(devUrl)
  } else {
    mainWindow.loadURL('app://localhost/')
  }

  mainWindow.on('closed', () => {
    mainWindow = null
  })
}

app.whenReady().then(async () => {
  const saved = loadPersistedSettings()
  if (saved.studioOptions) {
    try {
      await engine.setStudioOptions(JSON.stringify(saved.studioOptions))
    } catch {
      // ignore
    }
  }
  if (saved.exportOptions) {
    try {
      await engine.setExportOptions(JSON.stringify(saved.exportOptions))
    } catch {
      // ignore
    }
  }

  if (process.platform === 'darwin') {
    const dockIconPath = !app.isPackaged ? resolveMacDockIconPath() : undefined
    if (dockIconPath) {
      const dockIcon = nativeImage.createFromPath(dockIconPath)
      if (!dockIcon.isEmpty()) {
        app.dock?.setIcon(dockIcon)
      }
    }
    app.setAboutPanelOptions({
      applicationName: 'AssetStudioRust',
      applicationVersion: app.getVersion(),
      copyright: 'Copyright © AssetStudioRust Contributors',
      ...(dockIconPath ? { iconPath: dockIconPath } : {})
    })
  }

  registerAppProtocol()
  registerIpcHandlers()
  createWindow()

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) {
      createWindow()
    }
  })
})

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    app.quit()
  }
})

function registerIpcHandlers(): void {
  ipcMain.handle(
    'dialog:openFiles',
    async (_e, opts?: { title?: string, filters?: Electron.FileFilter[], multi?: boolean }) => {
      const props: Array<'openFile' | 'multiSelections'> = ['openFile']
      if (opts?.multi !== false) props.push('multiSelections')
      const res = await dialog.showOpenDialog(mainWindow!, {
        title: opts?.title || 'Select files',
        properties: props,
        filters: opts?.filters
      })
      return res.canceled ? [] : res.filePaths
    }
  )

  ipcMain.handle('dialog:openFolder', async (_e, title?: string) => {
    const res = await dialog.showOpenDialog(mainWindow!, {
      title: title || 'Select folder',
      properties: ['openDirectory', 'createDirectory']
    })
    return res.canceled ? null : res.filePaths[0] ?? null
  })

  ipcMain.handle(
    'dialog:saveFile',
    async (_e, opts: { title?: string, defaultPath?: string, filters?: Electron.FileFilter[] }) => {
      const res = await dialog.showSaveDialog(mainWindow!, {
        title: opts.title || 'Save file',
        defaultPath: opts.defaultPath,
        filters: opts.filters
      })
      return res.canceled ? null : res.filePath ?? null
    }
  )

  ipcMain.handle('shell:openPath', async (_e, targetPath: string) => {
    await shell.openPath(targetPath)
  })

  ipcMain.handle('shell:showItemInFolder', async (_e, targetPath: string) => {
    if (targetPath && fs.existsSync(targetPath)) {
      shell.showItemInFolder(targetPath)
    }
  })

  ipcMain.handle('clipboard:writeText', (_e, text: string) => {
    clipboard.writeText(text)
  })

  ipcMain.handle('window:setTitle', (_e, title: string) => {
    mainWindow?.setTitle(title)
  })

  ipcMain.handle('app:quit', () => {
    app.quit()
  })

  ipcMain.handle('settings:load', () => loadPersistedSettings())
  ipcMain.handle('settings:save', (_e, patch: Record<string, unknown>) => {
    const cur = loadPersistedSettings()
    const merged = { ...cur, ...patch }
    savePersistedSettings(merged)
    return merged
  })

  // Rust N-API Engine IPC handlers
  ipcMain.handle('engine:loadPaths', async (_e, paths: string[]) => JSON.parse(await engine.loadPaths(paths)))
  ipcMain.handle('engine:clear', async () => await engine.clear())
  ipcMain.handle('engine:getOverview', () => JSON.parse(engine.getOverview()))
  ipcMain.handle('engine:queryAssets', async (_e, query: unknown) => await engine.queryAssets(JSON.stringify(query)))
  ipcMain.handle('engine:getAssetsByIds', (_e, ids: number[]) => JSON.parse(engine.getAssetsByIds(ids)))
  ipcMain.handle('engine:getSceneHierarchy', () => JSON.parse(engine.getSceneHierarchy()))
  ipcMain.handle('engine:getClassStructures', () => JSON.parse(engine.getClassStructures()))
  ipcMain.handle('engine:getAssetPreview', async (_e, assetId: number, opts: unknown) =>
    JSON.parse(await engine.getAssetPreview(assetId, JSON.stringify(opts || {})))
  )
  ipcMain.handle('engine:getAssetDumpText', async (_e, assetId: number) => await engine.getAssetDumpText(assetId))
  ipcMain.handle('engine:getAssetDumpJson', async (_e, assetId: number) =>
    parseLosslessJson(await engine.getAssetDumpJson(assetId))
  )

  ipcMain.handle('engine:getStudioOptions', () => JSON.parse(engine.getStudioOptions()))
  ipcMain.handle('engine:setStudioOptions', async (_e, opts: Record<string, unknown>) => {
    await engine.setStudioOptions(JSON.stringify(opts))
    const cur = loadPersistedSettings()
    savePersistedSettings({ ...cur, studioOptions: opts })
  })

  ipcMain.handle('engine:getExportOptions', () => JSON.parse(engine.getExportOptions()))
  ipcMain.handle('engine:setExportOptions', async (_e, opts: Record<string, unknown>) => {
    await engine.setExportOptions(JSON.stringify(opts))
    const cur = loadPersistedSettings()
    savePersistedSettings({ ...cur, exportOptions: opts })
  })

  ipcMain.handle('engine:getGameOptions', () => JSON.parse(engine.getGameOptions()))
  ipcMain.handle('engine:setGameOptions', async (_e, opts: Record<string, unknown>) => {
    await engine.setGameOptions(JSON.stringify(opts))
  })

  ipcMain.handle('engine:loadAsmoFile', async (_e, filePath: string) => JSON.parse(await engine.loadAsmoFile(filePath)))
  ipcMain.handle('engine:saveAsmoFile', async (_e, filePath: string) => await engine.saveAsmoFile(filePath))
  ipcMain.handle('engine:setAssemblyFolder', (_e, dir: string | null) => engine.setAssemblyFolder(dir))
  ipcMain.handle('engine:getAssemblyFolder', () => engine.getAssemblyFolder())

  ipcMain.handle('engine:exportAssets', async (_e, ids: number[], outputDir: string, mode: string) =>
    JSON.parse(await engine.exportAssets(ids, outputDir, mode))
  )
  ipcMain.handle('engine:exportAssetsXml', async (_e, ids: number[], xmlPath: string) =>
    await engine.exportAssetsXml(ids, xmlPath, true)
  )
  ipcMain.handle('engine:exportAnimator', async (_e, animatorId: number, clipIds: number[], outputDir: string, asGlb: boolean) =>
    await engine.exportAnimator(animatorId, clipIds, outputDir, asGlb)
  )
  ipcMain.handle('engine:exportSceneSplit', async (_e, nodeIds: number[], clipIds: number[], outputDir: string, asGlb: boolean) =>
    JSON.parse(await engine.exportSceneSplit(nodeIds, clipIds, outputDir, asGlb))
  )
  ipcMain.handle('engine:exportSceneAllSplit', async (_e, outputDir: string, asGlb: boolean) =>
    JSON.parse(await engine.exportSceneAllSplit(outputDir, asGlb))
  )
  ipcMain.handle('engine:exportSceneMerge', async (_e, nodeIds: number[], clipIds: number[], outputFile: string, asGlb: boolean) =>
    await engine.exportSceneMerge(nodeIds, clipIds, outputFile, asGlb, true)
  )
  ipcMain.handle('engine:exportLive2d', async (_e, mocIds: number[] | null, clipIds: number[] | null, outputDir: string) =>
    JSON.parse(await engine.exportLive2d(mocIds, clipIds, outputDir))
  )
  ipcMain.handle('engine:exportClassStructures', async (_e, outputDir: string) =>
    await engine.exportClassStructures(outputDir)
  )
  ipcMain.handle('engine:extractArchives', async (_e, inputPaths: string[], outputDir: string, isFolder: boolean) =>
    await engine.extractArchives(inputPaths, outputDir, isFolder)
  )
  ipcMain.handle('engine:getLogs', () => JSON.parse(engine.getLogs()))
  ipcMain.handle('engine:clearLogs', () => engine.clearLogs())
}
