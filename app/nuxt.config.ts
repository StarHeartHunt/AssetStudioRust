import { readFileSync } from 'node:fs'

const appPkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as { version: string }
const appVersion = appPkg.version
const appBaseURL = process.env.NUXT_APP_BASE_URL || '/'
const normalizedBaseURL = appBaseURL.endsWith('/') ? appBaseURL : `${appBaseURL}/`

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
          type: 'image/x-icon',
          sizes: 'any',
          href: `${normalizedBaseURL}favicon.ico`
        },
        {
          rel: 'icon',
          type: 'image/png',
          sizes: '32x32',
          href: `${normalizedBaseURL}favicon-32x32.png`
        },
        {
          rel: 'icon',
          type: 'image/png',
          sizes: '16x16',
          href: `${normalizedBaseURL}favicon-16x16.png`
        },
        {
          rel: 'apple-touch-icon',
          sizes: '180x180',
          href: `${normalizedBaseURL}apple-touch-icon.png`
        },
        {
          rel: 'manifest',
          href: `${normalizedBaseURL}site.webmanifest`
        }
      ],
      meta: [
        { charset: 'utf-8' },
        { name: 'viewport', content: 'width=device-width, initial-scale=1' },
        { name: 'theme-color', content: '#23262f' },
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
