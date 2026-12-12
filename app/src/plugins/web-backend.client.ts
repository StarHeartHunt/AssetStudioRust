import { createWebAssetStudioApi } from '~/utils/webAssetStudio'

export default defineNuxtPlugin(() => {
  if (typeof window === 'undefined') return
  if (!window.assetStudio) {
    const config = useRuntimeConfig()
    const baseURL = config.app?.baseURL || '/'
    window.assetStudio = createWebAssetStudioApi(baseURL)
  }
})
