import { execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const release = args.includes('--release');
const locked = args.includes('--locked');
const profile = release ? 'release' : 'debug';

let targetTriple = null;
const targetIdx = args.indexOf('--target');
if (targetIdx !== -1 && args[targetIdx + 1]) {
  targetTriple = args[targetIdx + 1];
} else {
  const eqArg = args.find((a) => a.startsWith('--target='));
  if (eqArg) targetTriple = eqArg.slice('--target='.length);
}

const cargoCmd = [
  'cargo build -p assetstudio-napi',
  release ? '--release' : '',
  locked ? '--locked' : '',
  targetTriple ? `--target ${targetTriple}` : '',
]
  .filter(Boolean)
  .join(' ');

console.log(`[build-native] Running: ${cargoCmd}`);
execSync(cargoCmd, {
  cwd: root,
  stdio: 'inherit',
});

const isDarwin = targetTriple ? targetTriple.includes('darwin') : process.platform === 'darwin';
const isWindows = targetTriple ? targetTriple.includes('windows') : process.platform === 'win32';

let libName;
if (isDarwin) {
  libName = 'libassetstudio_napi.dylib';
} else if (isWindows) {
  libName = 'assetstudio_napi.dll';
} else {
  libName = 'libassetstudio_napi.so';
}

const src = targetTriple
  ? path.join(root, 'target', targetTriple, profile, libName)
  : path.join(root, 'target', profile, libName);
const destDir = path.join(root, 'app', 'native');
fs.mkdirSync(destDir, { recursive: true });
const dest = path.join(destDir, 'assetstudio_napi.node');

// Remove first so macOS Apple Silicon allocates a fresh inode instead of tripping cached vnode code signatures
fs.rmSync(dest, { force: true });
fs.copyFileSync(src, dest);
if (process.platform === 'darwin' && isDarwin) {
  try {
    execSync(`codesign --force --sign - "${dest}"`, { stdio: 'ignore' });
  } catch {
    // ignore if codesign unavailable
  }
}
console.log(`[build-native] Copied ${src} -> ${dest}`);
