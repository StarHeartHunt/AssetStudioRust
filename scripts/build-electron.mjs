import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const appDir = path.join(root, 'app');
const requireFromApp = createRequire(path.join(appDir, 'package.json'));
const esbuild = requireFromApp('esbuild');

await Promise.all([
  esbuild.build({
    entryPoints: [path.join(appDir, 'electron/main.ts')],
    outfile: path.join(appDir, 'dist-electron/main.cjs'),
    bundle: true,
    platform: 'node',
    format: 'cjs',
    external: ['electron', '*.node'],
    sourcemap: true,
  }),
  esbuild.build({
    entryPoints: [path.join(appDir, 'electron/preload.ts')],
    outfile: path.join(appDir, 'dist-electron/preload.cjs'),
    bundle: true,
    platform: 'node',
    format: 'cjs',
    external: ['electron'],
    sourcemap: true,
  }),
]);
console.log('[build-electron] Built app/dist-electron/main.cjs and app/dist-electron/preload.cjs');
