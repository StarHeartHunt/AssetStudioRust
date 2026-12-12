export default defineNuxtConfig({
  compatibilityDate: '2025-05-01',
  srcDir: 'src/',
  ssr: false,
  telemetry: false,
  devtools: { enabled: false },
  css: ['~/styles/app.css'],
  app: {
    head: {
      title: 'AssetStudioRust v0.20.0',
      meta: [
        { charset: 'utf-8' },
        { name: 'viewport', content: 'width=device-width, initial-scale=1' },
        {
          'http-equiv': 'Content-Security-Policy',
          content:
            "default-src 'self' app: http://localhost:* ws://localhost:* data: blob:; script-src 'self' 'unsafe-inline' app: http://localhost:*; style-src 'self' 'unsafe-inline' app: http://localhost:*; img-src 'self' app: data: blob:; media-src 'self' app: data: blob:; font-src 'self' app: data: blob:;",
        },
      ],
    },
  },
  typescript: {
    strict: true,
  },
  vite: {
    clearScreen: false,
  },
});
