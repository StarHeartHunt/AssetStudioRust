import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// Workaround for Node 26 + electron@35 extract-zip exiting before writing path.txt.
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const elecDir = path.join(root, 'app', 'node_modules', 'electron');
const pathTxt = path.join(elecDir, 'path.txt');

if (!fs.existsSync(elecDir) || fs.existsSync(pathTxt)) {
  process.exit(0);
}

const pkg = JSON.parse(fs.readFileSync(path.join(elecDir, 'package.json'), 'utf8'));
const ver = pkg.version;
const cacheBase =
  process.platform === 'darwin'
    ? path.join(os.homedir(), 'Library', 'Caches', 'electron')
    : path.join(os.homedir(), '.cache', 'electron');

let zipPath = null;
if (fs.existsSync(cacheBase)) {
  const targetPrefix = `electron-v${ver}-${process.platform}-`;
  for (const entry of fs.readdirSync(cacheBase, { withFileTypes: true })) {
    const sub = path.join(cacheBase, entry.name);
    if (entry.isDirectory()) {
      for (const f of fs.readdirSync(sub)) {
        if (f.startsWith(targetPrefix) && f.endsWith('.zip')) {
          zipPath = path.join(sub, f);
          break;
        }
      }
    } else if (entry.name.startsWith(targetPrefix) && entry.name.endsWith('.zip')) {
      zipPath = sub;
    }
    if (zipPath) break;
  }
}

if (zipPath && (process.platform === 'darwin' || process.platform === 'linux')) {
  const distDir = path.join(elecDir, 'dist');
  fs.rmSync(distDir, { recursive: true, force: true });
  fs.mkdirSync(distDir, { recursive: true });
  execFileSync('unzip', ['-oq', zipPath, '-d', distDir]);
  const binRel = process.platform === 'darwin' ? 'Electron.app/Contents/MacOS/Electron' : 'electron';
  fs.writeFileSync(pathTxt, binRel, 'utf8');
  console.log(`[ensure-electron] Restored Electron ${ver} binary from cache.`);
}
