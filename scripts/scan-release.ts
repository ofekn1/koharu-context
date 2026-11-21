#!/usr/bin/env bun

// Fork: the leak check for a public release. It fails when a release binary, or a
// file an NSIS installer unpacks, carries a user-profile path or a forbidden string.
// Compilers embed source paths in panic, tracing and `__FILE__` strings, so this
// runs on the final files rather than trusting the build setup.
//
//   bun scripts/scan-release.ts [--forbid <text>]... <file>...
//
// On a GitHub runner the check is generic: no `\Users\<name>` other than the
// runner's own account. Run anywhere else, it also forbids this machine's user
// name, home folder and checkout path, so a locally built file can't pass.
// A file named `*-setup.exe` is unpacked with 7-Zip and every file in it scanned.

import { spawnSync } from 'node:child_process'
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'

// Profile folders that name no person: the GitHub runner's account (and its 8.3 short name) and Windows' own.
const NEUTRAL_PROFILES = new Set(['runneradmin', 'runner~1', 'public', 'default', 'all users'])
const PROFILE_PATH = /[a-z]:[\\/]users[\\/]([^\\/\x00-\x1f"<>|:*?]+)/g

type Finding = { file: string; what: string; count: number }

function parseArgs(argv: string[]) {
  const forbid: string[] = []
  const files: string[] = []
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--forbid') {
      const text = argv[++i]
      if (!text) throw new Error('--forbid needs a value')
      forbid.push(text)
    } else {
      files.push(argv[i])
    }
  }
  if (files.length === 0) {
    throw new Error('usage: bun scripts/scan-release.ts [--forbid <text>]... <file>...')
  }
  return { forbid, files }
}

function machineStrings(): string[] {
  if (process.env.GITHUB_ACTIONS === 'true') return []
  const checkout = path.resolve(import.meta.dir, '..')
  return [os.userInfo().username, os.homedir(), checkout]
}

// Strings in a Windows binary are single-byte or UTF-16LE, and UTF-16 text can sit at
// either byte parity, so each file is read three ways.
function decodings(bytes: Buffer): string[] {
  return [
    bytes.toString('latin1'),
    bytes.toString('utf16le'),
    bytes.subarray(1).toString('utf16le'),
  ].map((text) => text.toLowerCase())
}

function countOf(haystack: string, needle: string): number {
  let count = 0
  for (let at = haystack.indexOf(needle); at !== -1; at = haystack.indexOf(needle, at + 1)) {
    count++
  }
  return count
}

function scanBytes(file: string, bytes: Buffer, forbid: string[]): Finding[] {
  const counts = new Map<string, number>()
  const add = (what: string, n: number) => n && counts.set(what, (counts.get(what) ?? 0) + n)
  for (const text of decodings(bytes)) {
    for (const match of text.matchAll(PROFILE_PATH)) {
      const profile = match[1].trim()
      if (!NEUTRAL_PROFILES.has(profile)) add(`profile path \\Users\\${profile}`, 1)
    }
    for (const needle of forbid) {
      // Paths turn up with either separator.
      const variants = new Set([needle, needle.replaceAll('\\', '/')].map((v) => v.toLowerCase()))
      for (const variant of variants) add(`forbidden "${needle}"`, countOf(text, variant))
    }
  }
  return [...counts].map(([what, count]) => ({ file, what, count }))
}

async function filesUnder(dir: string): Promise<string[]> {
  const entries = await readdir(dir, { recursive: true, withFileTypes: true })
  return entries.filter((e) => e.isFile()).map((e) => path.join(e.parentPath, e.name))
}

async function scanInstaller(installer: string, forbid: string[]): Promise<Finding[]> {
  const dir = await mkdtemp(path.join(os.tmpdir(), 'scan-release-'))
  try {
    const unpack = spawnSync('7z', ['x', '-y', `-o${dir}`, installer], { encoding: 'utf8' })
    if (unpack.error || unpack.status !== 0) {
      throw new Error(
        `7-Zip could not unpack ${installer}; it must be on PATH as 7z.\n${unpack.error ?? unpack.stderr}`,
      )
    }
    const findings: Finding[] = []
    for (const file of await filesUnder(dir)) {
      const shown = `${installer} > ${path.relative(dir, file)}`
      findings.push(...scanBytes(shown, await readFile(file), forbid))
    }
    return findings
  } finally {
    await rm(dir, { recursive: true, force: true })
  }
}

async function main() {
  const { forbid: given, files } = parseArgs(process.argv.slice(2))
  const forbid = [...given, ...machineStrings()]
  const findings: Finding[] = []
  for (const file of files) {
    findings.push(...scanBytes(file, await readFile(file), forbid))
    if (file.endsWith('-setup.exe')) findings.push(...(await scanInstaller(file, forbid)))
    console.log(`scanned ${file}`)
  }
  if (findings.length === 0) {
    console.log(`clean: no profile path or forbidden string in ${files.length} file(s)`)
    return
  }
  for (const { file, what, count } of findings) console.log(`${file}: ${what} (${count}x)`)
  process.exit(1)
}

main().catch((error) => {
  console.error(error instanceof Error ? error.message : error)
  process.exit(2)
})
