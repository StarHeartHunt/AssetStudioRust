#!/usr/bin/env node
/**
 * Release helper for AssetStudioRust.
 *
 * Usage:
 *   pnpm run release <version> [--dry-run] [--no-tag] [--no-changelog] [--allow-dirty]
 *
 * Examples:
 *   pnpm run release 0.21.0
 *   pnpm run release v0.21.0-rc.1 --dry-run
 */
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/

function printUsage() {
  console.error('Usage: pnpm run release <version> [--dry-run] [--no-tag] [--no-changelog] [--allow-dirty]')
  console.error('Example: pnpm run release 0.21.0')
}

function run(cmd, args, opts = {}) {
  return execFileSync(cmd, args, {
    cwd: root,
    encoding: 'utf8',
    stdio: opts.capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
    ...opts
  })
}

function updateWorkspaceCargoToml(filePath, nextVersion) {
  const original = fs.readFileSync(filePath, 'utf8')
  const lines = original.split('\n')
  let section = null
  let replaced = false
  let prevVersion = null
  const updatedInternalDeps = []

  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (trimmed.startsWith('[') && trimmed.endsWith(']')) {
      section = trimmed
      continue
    }
    if (section === '[workspace.package]' && !replaced) {
      const match = lines[i].match(/^(\s*version\s*=\s*")([^"]+)(".*)$/)
      if (match) {
        prevVersion = match[2]
        lines[i] = `${match[1]}${nextVersion}${match[3]}`
        replaced = true
      }
    } else if (section === '[workspace.dependencies]') {
      // Keep internal workspace path dependencies (path = "crates/...") version-synced for crates.io
      const depMatch = lines[i].match(
        /^(\s*([A-Za-z0-9_-]+)\s*=\s*\{[^}]*\bpath\s*=\s*"crates\/[^"]+"[^}]*\bversion\s*=\s*")([^"]+)(".*)$/
      )
      if (depMatch) {
        updatedInternalDeps.push({ name: depMatch[2], prev: depMatch[3] })
        lines[i] = `${depMatch[1]}${nextVersion}${depMatch[4]}`
      }
    }
  }

  if (!replaced) {
    throw new Error(`Could not find [workspace.package] version in ${filePath}`)
  }

  return { prevVersion, updatedInternalDeps, content: lines.join('\n') }
}

function updatePackageJsonVersion(filePath, nextVersion) {
  const original = fs.readFileSync(filePath, 'utf8')
  let prevVersion = null
  const content = original.replace(/^(\s*"version"\s*:\s*")([^"]+)(")/m, (_, prefix, current, suffix) => {
    prevVersion = current
    return `${prefix}${nextVersion}${suffix}`
  })
  if (prevVersion === null) {
    throw new Error(`Could not find "version" field in ${filePath}`)
  }
  return { prevVersion, content }
}

function parseArgs(argv) {
  let rawVersion = null
  const flags = {
    dryRun: false,
    noTag: false,
    noChangelog: false,
    allowDirty: false
  }

  for (const arg of argv) {
    if (arg === '--dry-run') flags.dryRun = true
    else if (arg === '--no-tag') flags.noTag = true
    else if (arg === '--no-changelog') flags.noChangelog = true
    else if (arg === '--allow-dirty') flags.allowDirty = true
    else if (arg === '-h' || arg === '--help') {
      printUsage()
      process.exit(0)
    } else if (arg.startsWith('-')) {
      console.error(`Unknown option: ${arg}`)
      printUsage()
      process.exit(1)
    } else if (!rawVersion) {
      rawVersion = arg
    } else {
      console.error(`Unexpected extra argument: ${arg}`)
      printUsage()
      process.exit(1)
    }
  }

  if (!rawVersion) {
    printUsage()
    process.exit(1)
  }

  const version = rawVersion.replace(/^v/, '')
  if (!SEMVER_RE.test(version)) {
    console.error(`Invalid SemVer version: "${rawVersion}". Expected format like 0.21.0 or 0.21.0-rc.1`)
    process.exit(1)
  }

  return { version, tag: `v${version}`, flags }
}

function main() {
  const { version, tag, flags } = parseArgs(process.argv.slice(2))

  // 1. Check git working tree state
  if (!flags.allowDirty && !flags.dryRun) {
    const status = run('git', ['status', '--porcelain'], { capture: true }).trim()
    if (status) {
      console.error('[release] Working tree is not clean. Commit or stash changes first (or pass --allow-dirty).')
      console.error(status)
      process.exit(1)
    }
  }

  // 2. Ensure target tag does not already exist
  let tagExists = false
  try {
    run('git', ['rev-parse', '-q', '--verify', `refs/tags/${tag}`], { capture: true })
    tagExists = true
  } catch {
    tagExists = false
  }
  if (tagExists) {
    console.error(`[release] Git tag "${tag}" already exists.`)
    process.exit(1)
  }

  // 3. Prepare manifest updates
  const cargoTomlPath = path.join(root, 'Cargo.toml')
  const rootPkgPath = path.join(root, 'package.json')
  const appPkgPath = path.join(root, 'app/package.json')

  const cargoRes = updateWorkspaceCargoToml(cargoTomlPath, version)
  const rootPkgRes = updatePackageJsonVersion(rootPkgPath, version)
  const appPkgRes = updatePackageJsonVersion(appPkgPath, version)

  console.log(`[release] Target version: ${version} (tag: ${tag})`)
  console.log(`  - Cargo.toml:       ${cargoRes.prevVersion} -> ${version}`)
  for (const dep of cargoRes.updatedInternalDeps) {
    console.log(`    - dep ${dep.name}: ${dep.prev} -> ${version}`)
  }
  console.log(`  - package.json:     ${rootPkgRes.prevVersion} -> ${version}`)
  console.log(`  - app/package.json: ${appPkgRes.prevVersion} -> ${version}`)

  if (flags.dryRun) {
    console.log('\n[release] --dry-run enabled; no files modified, no commit/tag created.')
    if (!flags.noChangelog) {
      console.log('\n[release] Changelog preview (git-cliff --tag ' + tag + ' --latest --strip all):\n')
      try {
        run('git-cliff', ['--config', 'cliff.toml', '--tag', tag, '--latest', '--strip', 'all'])
      } catch {
        console.warn('[release] git-cliff not found in PATH; skipped preview.')
      }
    }
    return
  }

  // 4. Write manifest updates & sync Cargo.lock
  fs.writeFileSync(cargoTomlPath, cargoRes.content, 'utf8')
  fs.writeFileSync(rootPkgPath, rootPkgRes.content, 'utf8')
  fs.writeFileSync(appPkgPath, appPkgRes.content, 'utf8')

  console.log('[release] Updating Cargo.lock workspace package versions...')
  run('cargo', ['update', '--workspace', '--offline'])

  // 5. Regenerate CHANGELOG.md via git-cliff
  const filesToStage = ['Cargo.toml', 'Cargo.lock', 'package.json', 'app/package.json']
  if (!flags.noChangelog) {
    console.log(`[release] Generating CHANGELOG.md via git-cliff (--tag ${tag})...`)
    try {
      run('git-cliff', ['--config', 'cliff.toml', '--tag', tag, '--output', 'CHANGELOG.md'])
      filesToStage.push('CHANGELOG.md')
    } catch (err) {
      console.error('[release] Failed to run git-cliff. Install it (`brew install git-cliff` or `cargo install git-cliff`) or pass --no-changelog.')
      throw err
    }
  }

  if (flags.noTag) {
    console.log('\n[release] --no-tag specified; manifests and CHANGELOG.md updated without creating commit/tag.')
    return
  }

  // 6. Commit release changes (if any) and create annotated tag
  run('git', ['add', ...filesToStage])
  const staged = run('git', ['diff', '--cached', '--name-only'], { capture: true }).trim()
  if (staged) {
    run('git', ['commit', '-m', `chore(release): ${tag}`])
  } else {
    console.log('[release] Manifests and changelog are already up to date; tagging current HEAD.')
  }
  run('git', ['tag', '-a', tag, '-m', `Release ${tag}`])

  let branch = 'main'
  try {
    branch = run('git', ['rev-parse', '--abbrev-ref', 'HEAD'], { capture: true }).trim() || 'main'
  } catch {
    // fallback to main
  }

  console.log(`\n[release] Created release commit and annotated tag ${tag}.`)
  console.log(`[release] Review with: git show --stat ${tag}`)
  console.log(`[release] Publish with: git push origin ${branch} --follow-tags`)
}

main()
