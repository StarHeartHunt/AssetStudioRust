export default defineNuxtConfig({
  modules: ['@nuxt/eslint'],
  ssr: false,
  devtools: { enabled: false },
  app: {
    head: {
      title: 'AssetStudioRust v0.20.0',
      meta: [
        { charset: 'utf-8' },
        { name: 'viewport', content: 'width=device-width, initial-scale=1' },
        {
          'http-equiv': 'Content-Security-Policy',
          'content':
            'default-src \'self\' app: http://localhost:* ws://localhost:* data: blob:; script-src \'self\' \'unsafe-inline\' app: http://localhost:*; style-src \'self\' \'unsafe-inline\' app: http://localhost:*; img-src \'self\' app: data: blob:; media-src \'self\' app: data: blob:; font-src \'self\' app: data: blob:;'
        }
      ]
    }
  },
  css: ['~/styles/app.css'],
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
