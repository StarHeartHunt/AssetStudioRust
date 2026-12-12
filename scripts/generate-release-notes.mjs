#!/usr/bin/env node
/**
 * Generate GitHub Release Notes by prepending a dynamic Quick Download table
 * (built from the real files in dist-artifacts/) ahead of the git-cliff changelog.
 *
 * Usage:
 *   node scripts/generate-release-notes.mjs \
 *     --artifacts-dir dist-artifacts \
 *     --tag v0.20.0 \
 *     --repo StarHeartHunt/AssetStudioRust \
 *     --changelog cliff-notes.md \
 *     --output release-notes.md \
 *     [--mac-signed true|false] \
 *     [--mac-notarized true|false]
 */
import fs from 'node:fs'
import path from 'node:path'

function parseArgs(argv) {
  const opts = {
    artifactsDir: 'dist-artifacts',
    tag: '',
    repo: 'StarHeartHunt/AssetStudioRust',
    changelog: '',
    output: 'release-notes.md',
    macSigned: false,
    macNotarized: false
  }

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]
    const next = argv[i + 1]
    if (arg === '--artifacts-dir' && next) {
      opts.artifactsDir = next
      i++
    } else if (arg === '--tag' && next) {
      opts.tag = next
      i++
    } else if (arg === '--repo' && next) {
      opts.repo = next
      i++
    } else if (arg === '--changelog' && next) {
      opts.changelog = next
      i++
    } else if (arg === '--output' && next) {
      opts.output = next
      i++
    } else if (arg === '--mac-signed' && next) {
      opts.macSigned = next === 'true'
      i++
    } else if (arg === '--mac-notarized' && next) {
      opts.macNotarized = next === 'true'
      i++
    } else {
      throw new Error(`Unknown or incomplete argument: ${arg}`)
    }
  }

  if (!opts.tag) {
    throw new Error('Missing required argument: --tag')
  }

  return opts
}

function formatBytes(bytes) {
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
  }
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  }
  if (bytes >= 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`
  }
  return `${bytes} B`
}

function main() {
  const opts = parseArgs(process.argv.slice(2))
  const version = opts.tag.replace(/^v/, '')
  const downloadBase = `https://github.com/${opts.repo}/releases/download/${encodeURIComponent(opts.tag)}`
  const [repoOwner, repoName] = opts.repo.split('/')
  const pagesUrl = `https://${repoOwner.toLowerCase()}.github.io/${repoName}/`

  const files = fs
    .readdirSync(opts.artifactsDir, { withFileTypes: true })
    .filter(entry => entry.isFile())
    .map((entry) => {
      const fullPath = path.join(opts.artifactsDir, entry.name)
      const stat = fs.statSync(fullPath)
      return { name: entry.name, size: stat.size }
    })
    .sort((a, b) => a.name.localeCompare(b.name))

  const matched = new Set()
  const pick = (regex) => {
    const found = files.find(f => regex.test(f.name))
    if (found) matched.add(found.name)
    return found ?? null
  }

  const link = (file, label) => {
    if (!file) return '—'
    const url = `${downloadBase}/${encodeURIComponent(file.name)}`
    return `[${label}](${url}) (${formatBytes(file.size)})`
  }

  const winExe = pick(/^AssetStudioRust-.*-win-x64\.exe$/)
  const winZip = pick(/^AssetStudioRust-.*-win-x64\.zip$/)
  const macArmDmg = pick(/^AssetStudioRust-.*-mac-arm64\.dmg$/)
  const macArmZip = pick(/^AssetStudioRust-.*-mac-arm64\.zip$/)
  const macX64Dmg = pick(/^AssetStudioRust-.*-mac-x64\.dmg$/)
  const macX64Zip = pick(/^AssetStudioRust-.*-mac-x64\.zip$/)
  const linuxAppImage = pick(/^AssetStudioRust-.*-linux-(?:x86_64|x64)\.AppImage$/)
  const linuxTar = pick(/^AssetStudioRust-.*-linux-(?:x86_64|x64)\.tar\.gz$/)

  const cliWin = pick(/^assetstudio-cli-.*-windows-x64\.zip$/)
  const cliMacArm = pick(/^assetstudio-cli-.*-macos-arm64\.tar\.gz$/)
  const cliMacX64 = pick(/^assetstudio-cli-.*-macos-x64\.tar\.gz$/)
  const cliLinux = pick(/^assetstudio-cli-.*-linux-x64\.tar\.gz$/)
  const checksums = pick(/^SHA256SUMS\.txt$/)

  const cliLinks = [
    cliWin ? link(cliWin, 'Windows x64 (.zip)') : null,
    cliMacArm ? link(cliMacArm, 'macOS Apple Silicon (.tar.gz)') : null,
    cliMacX64 ? link(cliMacX64, 'macOS Intel (.tar.gz)') : null,
    cliLinux ? link(cliLinux, 'Linux x64 (.tar.gz)') : null
  ].filter(Boolean)

  const crateLinks = ['assetstudio-core', 'assetstudio-export', 'assetstudio-cli']
    .map(name => `[\`${name}\`](https://crates.io/crates/${name}/${encodeURIComponent(version)})`)
    .join(' · ')

  let macNote
  if (opts.macSigned && opts.macNotarized) {
    macNote = '- **macOS**: Signed with Apple Developer ID and notarized by Apple.'
  } else if (opts.macSigned) {
    macNote = '- **macOS**: Signed with Apple Developer ID (not notarized). If Gatekeeper blocks first launch, right-click → **Open** or run `xattr -cr /Applications/AssetStudioRust.app`.'
  } else {
    macNote = '- **macOS**: Unsigned build. If Gatekeeper reports the app is damaged or unverified, run `xattr -cr /Applications/AssetStudioRust.app` after moving it to Applications.'
  }

  const lines = [
    '## Quick Download',
    '',
    `> **Web Version (No Install):** Launch directly in your browser at **[${repoOwner.toLowerCase()}.github.io/${repoName}](${pagesUrl})** — 100% client-side WebAssembly (your files never leave your device).`,
    '',
    '### Desktop App (GUI)',
    '',
    '| Platform | Recommended | Portable / Archive |',
    '|---|---|---|',
    `| **Windows (x64)** | ${link(winExe, 'Installer (.exe)')} | ${link(winZip, 'Portable (.zip)')} |`,
    `| **macOS (Apple Silicon / arm64)** | ${link(macArmDmg, 'Disk Image (.dmg)')} | ${link(macArmZip, 'App Archive (.zip)')} |`,
    `| **macOS (Intel / x64)** | ${link(macX64Dmg, 'Disk Image (.dmg)')} | ${link(macX64Zip, 'App Archive (.zip)')} |`,
    `| **Linux (x64)** | ${link(linuxAppImage, 'AppImage')} | ${link(linuxTar, 'Tarball (.tar.gz)')} |`,
    '',
    '### CLI & Rust Crates',
    '',
    '| Channel | Download / Install |',
    '|---|---|',
    `| **Prebuilt CLI** | ${cliLinks.length > 0 ? cliLinks.join('<br>') : '—'} |`,
    `| **Cargo Install** | \`cargo install assetstudio-cli\` |`,
    `| **crates.io** | ${crateLinks} |`,
    `| **Checksums** | ${checksums ? link(checksums, 'SHA256SUMS.txt') : '—'} |`
  ]

  const extraFiles = files.filter(f => !matched.has(f.name))
  if (extraFiles.length > 0) {
    lines.push('', '### Other Assets', '')
    for (const file of extraFiles) {
      lines.push(`- ${link(file, file.name)}`)
    }
  }

  lines.push(
    '',
    '<details>',
    '<summary>Installation Notes</summary>',
    '',
    macNote,
    '- **Windows**: Unsigned build. If Windows SmartScreen appears, click **More info → Run anyway**.',
    '- **Linux**: For AppImage, make it executable first: `chmod +x AssetStudioRust-*.AppImage`.',
    '',
    '</details>'
  )

  if (opts.changelog && fs.existsSync(opts.changelog)) {
    const changelogBody = fs.readFileSync(opts.changelog, 'utf8').trim()
    if (changelogBody) {
      lines.push('', '---', '', changelogBody)
    }
  }

  const outputContent = `${lines.join('\n')}\n`
  fs.writeFileSync(opts.output, outputContent, 'utf8')
  console.log(`[generate-release-notes] Wrote ${opts.output} (${files.length} artifacts indexed, ${extraFiles.length} extra).`)
}

main()
