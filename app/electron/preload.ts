import { contextBridge, ipcRenderer, webUtils } from 'electron'

const api = {
  isWeb: false,
  getPathForFile: (file: File): string => webUtils.getPathForFile(file),
  openFiles: (opts?: { title?: string, filters?: Array<{ name: string, extensions: string[] }>, multi?: boolean }) =>
    ipcRenderer.invoke('dialog:openFiles', opts) as Promise<string[]>,
  openFolder: (title?: string, _mode?: 'open' | 'export') => ipcRenderer.invoke('dialog:openFolder', title) as Promise<string | null>,
  saveFile: (opts: { title?: string, defaultPath?: string, filters?: Array<{ name: string, extensions: string[] }> }) =>
    ipcRenderer.invoke('dialog:saveFile', opts) as Promise<string | null>,
  openPath: (targetPath: string) => ipcRenderer.invoke('shell:openPath', targetPath) as Promise<void>,
  showItemInFolder: (targetPath: string) => ipcRenderer.invoke('shell:showItemInFolder', targetPath) as Promise<void>,
  copyText: (text: string) => ipcRenderer.invoke('clipboard:writeText', text) as Promise<void>,
  setTitle: (title: string) => ipcRenderer.invoke('window:setTitle', title) as Promise<void>,
  quit: () => ipcRenderer.invoke('app:quit') as Promise<void>,
  loadSettings: () => ipcRenderer.invoke('settings:load') as Promise<Record<string, unknown>>,
  saveSettings: (patch: Record<string, unknown>) =>
    ipcRenderer.invoke('settings:save', patch) as Promise<Record<string, unknown>>,

  // Engine methods
  loadPaths: (paths: string[]) => ipcRenderer.invoke('engine:loadPaths', paths),
  clear: () => ipcRenderer.invoke('engine:clear'),
  getOverview: () => ipcRenderer.invoke('engine:getOverview'),
  queryAssets: (query: unknown) => ipcRenderer.invoke('engine:queryAssets', query) as Promise<number[]>,
  getAssetsByIds: (ids: number[]) => ipcRenderer.invoke('engine:getAssetsByIds', ids),
  getSceneHierarchy: () => ipcRenderer.invoke('engine:getSceneHierarchy'),
  getClassStructures: () => ipcRenderer.invoke('engine:getClassStructures'),
  getAssetPreview: (assetId: number, opts?: unknown) =>
    ipcRenderer.invoke('engine:getAssetPreview', assetId, opts),
  getAssetDumpText: (assetId: number) =>
    ipcRenderer.invoke('engine:getAssetDumpText', assetId) as Promise<string>,
  getAssetDumpJson: (assetId: number) => ipcRenderer.invoke('engine:getAssetDumpJson', assetId),
  getStudioOptions: () => ipcRenderer.invoke('engine:getStudioOptions'),
  setStudioOptions: (opts: unknown) => ipcRenderer.invoke('engine:setStudioOptions', opts),
  getExportOptions: () => ipcRenderer.invoke('engine:getExportOptions'),
  setExportOptions: (opts: unknown) => ipcRenderer.invoke('engine:setExportOptions', opts),
  getGameOptions: () => ipcRenderer.invoke('engine:getGameOptions'),
  setGameOptions: (opts: unknown) => ipcRenderer.invoke('engine:setGameOptions', opts),
  loadAsmoFile: (filePath: string) => ipcRenderer.invoke('engine:loadAsmoFile', filePath),
  saveAsmoFile: (filePath: string) => ipcRenderer.invoke('engine:saveAsmoFile', filePath),
  setAssemblyFolder: (dir: string | null) => ipcRenderer.invoke('engine:setAssemblyFolder', dir),
  getAssemblyFolder: () => ipcRenderer.invoke('engine:getAssemblyFolder') as Promise<string | null>,
  exportAssets: (ids: number[], outputDir: string, mode: string) =>
    ipcRenderer.invoke('engine:exportAssets', ids, outputDir, mode),
  exportAssetsXml: (ids: number[], xmlPath: string) =>
    ipcRenderer.invoke('engine:exportAssetsXml', ids, xmlPath),
  exportAnimator: (animatorId: number, clipIds: number[], outputDir: string, asGlb: boolean) =>
    ipcRenderer.invoke('engine:exportAnimator', animatorId, clipIds, outputDir, asGlb),
  exportSceneSplit: (nodeIds: number[], clipIds: number[], outputDir: string, asGlb: boolean) =>
    ipcRenderer.invoke('engine:exportSceneSplit', nodeIds, clipIds, outputDir, asGlb),
  exportSceneAllSplit: (outputDir: string, asGlb: boolean) =>
    ipcRenderer.invoke('engine:exportSceneAllSplit', outputDir, asGlb),
  exportSceneMerge: (nodeIds: number[], clipIds: number[], outputFile: string, asGlb: boolean) =>
    ipcRenderer.invoke('engine:exportSceneMerge', nodeIds, clipIds, outputFile, asGlb),
  exportLive2d: (mocIds: number[] | null, clipIds: number[] | null, outputDir: string) =>
    ipcRenderer.invoke('engine:exportLive2d', mocIds, clipIds, outputDir),
  exportClassStructures: (outputDir: string) =>
    ipcRenderer.invoke('engine:exportClassStructures', outputDir) as Promise<number>,
  extractArchives: (inputPaths: string[], outputDir: string, isFolder: boolean) =>
    ipcRenderer.invoke('engine:extractArchives', inputPaths, outputDir, isFolder) as Promise<number>,
  getLogs: () => ipcRenderer.invoke('engine:getLogs'),
  clearLogs: () => ipcRenderer.invoke('engine:clearLogs')
}

contextBridge.exposeInMainWorld('assetStudio', api)

export type AssetStudioApi = typeof api
