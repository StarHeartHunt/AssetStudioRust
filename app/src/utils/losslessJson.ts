/**
 * Lossless JSON parsing and stringification that preserves 64-bit signed/unsigned
 * integers outside JavaScript's IEEE-754 safe integer range as `BigInt`.
 */

export function parseLosslessJson(text: string): unknown {
  // Any integer outside [-9007199254740991, 9007199254740991] has at least 16 digits.
  if (!/\d{16}/.test(text)) {
    return JSON.parse(text)
  }

  let i = 0
  const len = text.length

  function skipWs(): void {
    while (i < len) {
      const ch = text.charCodeAt(i)
      if (ch === 32 || ch === 9 || ch === 10 || ch === 13) {
        i++
      } else {
        break
      }
    }
  }

  function parseString(): string {
    const start = i
    i++ // opening '"'
    while (i < len) {
      const ch = text.charCodeAt(i)
      if (ch === 34) { // '"'
        i++
        return JSON.parse(text.slice(start, i)) as string
      }
      if (ch === 92) { // '\\'
        i += 2
      } else {
        i++
      }
    }
    throw new SyntaxError(`Unterminated string in JSON at position ${start}`)
  }

  function parseNumber(): number | bigint {
    const start = i
    let isFloat = false
    if (text.charCodeAt(i) === 45) i++ // '-'
    if (i >= len) throw new SyntaxError(`Unexpected end of number at ${start}`)
    if (text.charCodeAt(i) === 48) { // '0'
      i++
    } else if (text.charCodeAt(i) >= 49 && text.charCodeAt(i) <= 57) {
      while (i < len && text.charCodeAt(i) >= 48 && text.charCodeAt(i) <= 57) i++
    } else {
      throw new SyntaxError(`Invalid number at position ${start}`)
    }
    if (i < len && text.charCodeAt(i) === 46) { // '.'
      isFloat = true
      i++
      if (i >= len || text.charCodeAt(i) < 48 || text.charCodeAt(i) > 57) {
        throw new SyntaxError(`Invalid fractional number at position ${start}`)
      }
      while (i < len && text.charCodeAt(i) >= 48 && text.charCodeAt(i) <= 57) i++
    }
    if (i < len && (text.charCodeAt(i) === 101 || text.charCodeAt(i) === 69)) { // 'e' | 'E'
      isFloat = true
      i++
      if (i < len && (text.charCodeAt(i) === 43 || text.charCodeAt(i) === 45)) i++
      if (i >= len || text.charCodeAt(i) < 48 || text.charCodeAt(i) > 57) {
        throw new SyntaxError(`Invalid exponent at position ${start}`)
      }
      while (i < len && text.charCodeAt(i) >= 48 && text.charCodeAt(i) <= 57) i++
    }
    const raw = text.slice(start, i)
    if (isFloat) {
      return Number(raw)
    }
    const num = Number(raw)
    if (Number.isSafeInteger(num) && (raw === '-0' || String(num) === raw)) {
      return num
    }
    return BigInt(raw)
  }

  function parseArray(): unknown[] {
    i++ // '['
    const arr: unknown[] = []
    skipWs()
    if (i < len && text.charCodeAt(i) === 93) { // ']'
      i++
      return arr
    }
    while (true) {
      skipWs()
      arr.push(parseValue())
      skipWs()
      if (i >= len) throw new SyntaxError('Unexpected end of JSON array')
      const ch = text.charCodeAt(i)
      if (ch === 93) { // ']'
        i++
        return arr
      }
      if (ch !== 44) { // ','
        throw new SyntaxError(`Expected ',' or ']' at position ${i}`)
      }
      i++
    }
  }

  function parseObject(): Record<string, unknown> {
    i++ // '{'
    const obj: Record<string, unknown> = {}
    skipWs()
    if (i < len && text.charCodeAt(i) === 125) { // '}'
      i++
      return obj
    }
    while (true) {
      skipWs()
      if (i >= len || text.charCodeAt(i) !== 34) {
        throw new SyntaxError(`Expected string key in JSON object at position ${i}`)
      }
      const key = parseString()
      skipWs()
      if (i >= len || text.charCodeAt(i) !== 58) { // ':'
        throw new SyntaxError(`Expected ':' after key at position ${i}`)
      }
      i++
      skipWs()
      const value = parseValue()
      // Use defineProperty (matching JSON.parse's CreateDataProperty) so legitimate
      // "__proto__" fields are preserved as own enumerable data properties safely.
      Object.defineProperty(obj, key, {
        value,
        writable: true,
        enumerable: true,
        configurable: true
      })
      skipWs()
      if (i >= len) throw new SyntaxError('Unexpected end of JSON object')
      const ch = text.charCodeAt(i)
      if (ch === 125) { // '}'
        i++
        return obj
      }
      if (ch !== 44) { // ','
        throw new SyntaxError(`Expected ',' or '}' at position ${i}`)
      }
      i++
    }
  }

  function parseValue(): unknown {
    skipWs()
    if (i >= len) throw new SyntaxError('Unexpected end of JSON input')
    const ch = text.charCodeAt(i)
    if (ch === 123) return parseObject() // '{'
    if (ch === 91) return parseArray() // '['
    if (ch === 34) return parseString() // '"'
    if (ch === 116 && text.startsWith('true', i)) {
      i += 4
      return true
    }
    if (ch === 102 && text.startsWith('false', i)) {
      i += 5
      return false
    }
    if (ch === 110 && text.startsWith('null', i)) {
      i += 4
      return null
    }
    if (ch === 45 || (ch >= 48 && ch <= 57)) {
      return parseNumber()
    }
    throw new SyntaxError(`Unexpected token '${text[i]}' at position ${i}`)
  }

  const result = parseValue()
  skipWs()
  if (i !== len) {
    throw new SyntaxError(`Unexpected trailing token at position ${i}`)
  }
  return result
}

export function stringifyLosslessJson(value: unknown, indent = 2): string {
  const padUnit = indent > 0 ? ' '.repeat(indent) : ''

  function serialize(val: unknown, depth: number): string | undefined {
    if (val === null) return 'null'
    if (typeof val === 'bigint') return val.toString()
    if (typeof val === 'number') return Number.isFinite(val) ? String(val) : 'null'
    if (typeof val === 'boolean') return val ? 'true' : 'false'
    if (typeof val === 'string') return JSON.stringify(val)
    if (typeof val !== 'object') return undefined

    if (typeof (val as { toJSON?: unknown }).toJSON === 'function') {
      return serialize((val as { toJSON: () => unknown }).toJSON(), depth)
    }

    if (Array.isArray(val)) {
      if (val.length === 0) return '[]'
      const parts = val.map(item => serialize(item, depth + 1) ?? 'null')
      if (!padUnit) return `[${parts.join(',')}]`
      const childPad = padUnit.repeat(depth + 1)
      const closePad = padUnit.repeat(depth)
      return `[\n${parts.map(p => `${childPad}${p}`).join(',\n')}\n${closePad}]`
    }

    const entries: string[] = []
    for (const [k, v] of Object.entries(val as Record<string, unknown>)) {
      const rendered = serialize(v, depth + 1)
      if (rendered !== undefined) {
        const sep = padUnit ? ': ' : ':'
        entries.push(`${JSON.stringify(k)}${sep}${rendered}`)
      }
    }
    if (entries.length === 0) return '{}'
    if (!padUnit) return `{${entries.join(',')}}`
    const childPad = padUnit.repeat(depth + 1)
    const closePad = padUnit.repeat(depth)
    return `{\n${entries.map(e => `${childPad}${e}`).join(',\n')}\n${closePad}}`
  }

  return serialize(value, 0) ?? ''
}
