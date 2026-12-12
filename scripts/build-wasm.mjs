import { execFileSync, execSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const args = process.argv.slice(2)
const release = args.includes('--release')
const profileDir = release ? 'wasm-release' : 'debug'
const targetTriple = 'wasm32-unknown-unknown'

function readLockedWasmBindgenVersion() {
  try {
    const lock = fs.readFileSync(path.join(root, 'Cargo.lock'), 'utf8')
    const match = lock.match(/name = "wasm-bindgen"\r?\nversion = "([^"]+)"/)
    return match?.[1] ?? null
  } catch {
    return null
  }
}

function findExecutable(name) {
  try {
    execFileSync(name, ['--version'], { stdio: 'ignore' })
    return name
  } catch {
    return null
  }
}

const wasmBindgenBin = findExecutable('wasm-bindgen')
const lockedVer = readLockedWasmBindgenVersion()
if (!wasmBindgenBin) {
  const verHint = lockedVer ? ` --version ${lockedVer}` : ''
  console.error(
    `[build-wasm] Error: "wasm-bindgen" CLI was not found in PATH.\n`
    + `Install it with:\n  cargo install wasm-bindgen-cli${verHint} --locked`
  )
  process.exit(1)
}

const cargoArgs = ['build', '-p', 'assetstudio-wasm', '--target', targetTriple]
if (release) cargoArgs.push('--profile', 'wasm-release')

console.log(`[build-wasm] Running: cargo ${cargoArgs.join(' ')}`)
execFileSync('cargo', cargoArgs, {
  cwd: root,
  stdio: 'inherit'
})

const wasmInput = path.join(root, 'target', targetTriple, profileDir, 'assetstudio_wasm.wasm')
const outDir = path.join(root, 'app', 'public', 'wasm')
fs.mkdirSync(outDir, { recursive: true })

const bindgenArgs = [
  '--target',
  'web',
  '--out-dir',
  outDir,
  '--out-name',
  'assetstudio_wasm',
  wasmInput
]
console.log(`[build-wasm] Running: ${wasmBindgenBin} ${bindgenArgs.join(' ')}`)
execFileSync(wasmBindgenBin, bindgenArgs, {
  cwd: root,
  stdio: 'inherit'
})

const outWasm = path.join(outDir, 'assetstudio_wasm_bg.wasm')
const wasmOptBin = findExecutable('wasm-opt')
if (release && wasmOptBin && fs.existsSync(outWasm)) {
  console.log('[build-wasm] Optimizing WebAssembly binary with wasm-opt -Os ...')
  try {
    execFileSync(
      wasmOptBin,
      [
        '-Os',
        '--enable-bulk-memory',
        '--enable-nontrapping-float-to-int',
        '--enable-sign-ext',
        '--enable-mutable-globals',
        '-o',
        outWasm,
        outWasm
      ],
      { cwd: root, stdio: 'inherit' }
    )
  } catch {
    console.warn('[build-wasm] wasm-opt failed; keeping unoptimized wasm-bindgen output.')
  }
} else if (release && !wasmOptBin) {
  console.log('[build-wasm] Note: wasm-opt not found (optional); skipping secondary binary size pass.')
}

// Keep outDir clean of unused .d.ts / package artifacts if any
const stat = fs.statSync(outWasm)
const mb = (stat.size / (1024 * 1024)).toFixed(2)
console.log(`[build-wasm] Built ${outWasm} (${mb} MiB)`)
void execSync
