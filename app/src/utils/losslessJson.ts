/**
 * Lossless JSON parsing and stringification that preserves 64-bit signed/unsigned
 * integers outside JavaScript's IEEE-754 safe integer range as `BigInt`, powered by
 * native ES2026 `JSON.parse` reviver `context.source` and `JSON.rawJSON`.
 */

interface JsonParseContext {
  source?: string
}

type NativeJson = Omit<typeof JSON, 'parse'> & {
  parse(
    text: string,
    reviver?: (this: unknown, key: string, value: unknown, context?: JsonParseContext) => unknown
  ): unknown
  rawJSON?: (text: string) => unknown
}

const nativeJSON = JSON as NativeJson

export function parseLosslessJson(text: string): unknown {
  // Any integer outside [-9007199254740991, 9007199254740991] has at least 16 digits.
  if (!/\d{16}/.test(text)) {
    return JSON.parse(text)
  }

  return nativeJSON.parse(text, (_key, value, context) => {
    if (
      typeof value === 'number'
      && !Number.isSafeInteger(value)
      && context?.source !== undefined
      && /^-?\d+$/.test(context.source)
    ) {
      return BigInt(context.source)
    }
    return value
  })
}

export function stringifyLosslessJson(value: unknown, indent = 2): string {
  return JSON.stringify(
    value,
    (_key, val) => {
      if (typeof val !== 'bigint') return val
      const raw = val.toString()
      return typeof nativeJSON.rawJSON === 'function' ? nativeJSON.rawJSON(raw) : raw
    },
    indent
  ) ?? ''
}
