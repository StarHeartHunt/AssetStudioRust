// @ts-check
import withNuxt from './.nuxt/eslint.config.mjs'

export default withNuxt(
  {
    ignores: [
      'dist-electron/**',
      'native/**',
      'public/wasm/**',
      'release/**',
      'out/**'
    ]
  },
  {
    rules: {
      'vue/brace-style': ['error', '1tbs', { allowSingleLine: true }],
      'vue/max-attributes-per-line': ['error', {
        singleline: { max: 3 },
        multiline: { max: 1 }
      }]
    }
  }
)
