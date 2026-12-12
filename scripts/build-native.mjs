import { execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const release = process.argv.includes('--release');
const profile = release ? 'release' : 'debug';

console.log(`[build-native] Building assetstudio-napi (${profile})...`);
execSync(`cargo build -p assetstudio-napi ${release ? '--release' : ''}`, {
  cwd: root,
  stdio: 'inherit',
});

let libName;
if (process.platform === 'darwin') {
  libName = 'libassetstudio_napi.dylib';
} else if (process.platform === 'win32') {
  libName = 'assetstudio_napi.dll';
} else {
  libName = 'libassetstudio_napi.so';
}

const src = path.join(root, 'target', profile, libName);
const destDir = path.join(root, 'app', 'native');
fs.mkdirSync(destDir, { recursive: true });
const dest = path.join(destDir, 'assetstudio_napi.node');
// Remove first so macOS Apple Silicon creates a fresh inode instead of tripping cached vnode code signatures
fs.rmSync(dest, { force: true });
fs.copyFileSync(src, dest);
if (process.platform === 'darwin') {
  try {
    execSync(`codesign --force --sign - "${dest}"`, { stdio: 'ignore' });
  } catch {
    // ignore if codesign unavailable
  }
}
console.log(`[build-native] Copied ${src} -> ${dest}`);
