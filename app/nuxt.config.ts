import { readFileSync } from 'node:fs'

const appPkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as { version: string }
const appVersion = appPkg.version
const appBaseURL = process.env.NUXT_APP_BASE_URL || '/'

export default defineNuxtConfig({
  modules: ['@nuxt/eslint'],
  ssr: false,
  devtools: { enabled: false },
  app: {
    baseURL: appBaseURL,
    head: {
      title: `AssetStudioRust v${appVersion}`,
      link: [
        {
          rel: 'icon',
          type: 'image/svg+xml',
          href: 'data:image/svg+xml,%3Csvg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"%3E%3Crect width="64" height="64" rx="14" fill="%232563eb"/%3E%3Cpath d="M32 12 50 22v20L32 52 14 42V22z" fill="none" stroke="%23fff" stroke-width="4" stroke-linejoin="round"/%3E%3Cpath d="M14 22l18 10 18-10M32 32v20" fill="none" stroke="%23fff" stroke-width="4" stroke-linejoin="round"/%3E%3C/svg%3E'
        }
      ],
      meta: [
        { charset: 'utf-8' },
        { name: 'viewport', content: 'width=device-width, initial-scale=1' },
        {
          'http-equiv': 'Content-Security-Policy',
          'content':
            'default-src \'self\' app: http://localhost:* ws://localhost:* data: blob:; script-src \'self\' \'unsafe-inline\' \'wasm-unsafe-eval\' app: http://localhost:* blob:; worker-src \'self\' blob:; connect-src \'self\' app: http://localhost:* ws://localhost:* data: blob:; style-src \'self\' \'unsafe-inline\' app: http://localhost:*; img-src \'self\' app: data: blob:; media-src \'self\' app: data: blob:; font-src \'self\' app: data: blob:;'
        }
      ]
    }
  },
  css: ['~/styles/app.css'],
  runtimeConfig: {
    public: {
      appVersion
    }
  },
  srcDir: 'src/',
  compatibilityDate: '2025-05-01',
  vite: {
    clearScreen: false
  },
  typescript: {
    strict: true
  },
  telemetry: false,
  eslint: {
    config: {
      stylistic: {
        commaDangle: 'never',
        braceStyle: '1tbs'
      }
    }
  }
})
