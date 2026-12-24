import { createHash } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, describe, expect, it } from 'vitest'
import { buildNativeUi } from '../src/build.mjs'
import { pkg } from './helpers'

const dir = mkdtempSync(join(tmpdir(), 'native-ui-build-'))
afterAll(() => rmSync(dir, { recursive: true, force: true }))

const write = (name: string, source: string) => {
  const file = join(dir, name)
  writeFileSync(file, source)
  return file
}

describe('buildNativeUi', () => {
  it('writes an IIFE bundle with its hash, after the smoke run', async () => {
    const outfile = join(dir, 'counter.js')
    const r = await buildNativeUi({ entry: join(pkg, 'conformance/apps/counter.tsx'), outfile, ns: 'demo' })
    const source = readFileSync(outfile, 'utf8')
    expect(r.outfile).toBe(outfile)
    expect(r.bytes).toBe(Buffer.byteLength(source))
    expect(r.sha256).toBe(createHash('sha256').update(source).digest('hex'))
    expect(r.ready?.pages).toEqual([{ name: 'root', modal: false, fullScreen: false }])
    expect(r.warnings).toEqual([])
    expect(source).toMatch(/^("use strict";)?\(\(\)=>\{/)
    expect(source).not.toMatch(/\bimport\b|\brequire\(/)
    expect(r.bytes).toBeLessThan(64 * 1024)
    // No defineWidget, no widget code: the declaration checks and the icon list stay out.
    expect(source).not.toContain('kebab-case Lucide name')
    expect(source).not.toContain('"trending-up"')
  })

  it('refuses a bad namespace', async () => {
    await expect(buildNativeUi({ entry: 'x.tsx', outfile: join(dir, 'x.js'), ns: 'Bad NS' })).rejects.toThrow(
      /ns must match/,
    )
  })

  it('does not write a bundle that fails the smoke run', async () => {
    const entry = write(
      'no-root.tsx',
      "import { defineApp, Text } from '@iii-dev/native-ui'\ndefineApp({ pages: { main: () => <Text>hi</Text> } })\n",
    )
    const outfile = join(dir, 'no-root.js')
    await expect(buildNativeUi({ entry, outfile, ns: 'demo' })).rejects.toThrow(/root/)
    expect(existsSync(outfile)).toBe(false)
  })

  const big = (kib: number) =>
    `import { defineApp, Text } from '@iii-dev/native-ui'\nconst blob = ${JSON.stringify('x'.repeat(kib * 1024))}\ndefineApp({ pages: { root: () => <Text>{blob.slice(0, 3)}</Text> } })\n`
  it('fails above limits.bundleFailBytes and warns above limits.bundleWarnBytes', async () => {
    const warn = await buildNativeUi({
      entry: write('warn.tsx', big(160)),
      outfile: join(dir, 'warn.js'),
      ns: 'demo',
      log: { info() {}, warn() {}, error() {} },
    })
    expect(warn.warnings[0]).toMatch(/above 128\.0 KiB/)
    await expect(
      buildNativeUi({ entry: write('fail.tsx', big(300)), outfile: join(dir, 'fail.js'), ns: 'demo' }),
    ).rejects.toThrow(/above the 256\.0 KiB limit/)
    expect(existsSync(join(dir, 'fail.js'))).toBe(false)
  })

  it('lets a bigger app ask for its own limit, says how far over the usual one it is, and still has an end', async () => {
    const quiet = { info() {}, warn() {}, error() {} }
    const outfile = join(dir, 'bigger.js')
    const build = (kib: number, failBytes: number) =>
      buildNativeUi({ entry: write('bigger.tsx', big(kib)), outfile, ns: 'demo', failBytes, log: quiet })
    const r = await build(300, 384 * 1024)
    expect(r.bytes).toBeGreaterThan(300 * 1024)
    expect(existsSync(outfile)).toBe(true)
    const over = ((r.bytes - 256 * 1024) / 1024).toFixed(1)
    expect(r.warnings).toEqual([
      expect.stringMatching(/above 128\.0 KiB/),
      expect.stringContaining(`${over} KiB over the usual 256.0 KiB limit; this app's own is 384.0 KiB`),
    ])
    await expect(build(400, 384 * 1024)).rejects.toThrow(/above the 384\.0 KiB limit \(the build's failBytes\)/)
    // Under the usual limit there is nothing to say of it.
    expect((await build(160, 384 * 1024)).warnings).toHaveLength(1)
  })

  it('refuses a limit above what the iii app takes, before it builds', async () => {
    const outfile = join(dir, 'never.js')
    const build = (failBytes: number) => buildNativeUi({ entry: 'no-such-file.tsx', outfile, ns: 'demo', failBytes })
    await expect(build(1024 * 1024 + 1)).rejects.toThrow(/above the 1024\.0 KiB the iii app takes/)
    await expect(build(0)).rejects.toThrow(/failBytes must be a whole number of bytes above 0/)
    // The most it takes is a limit like another: here only the entry is missing.
    await expect(build(1024 * 1024)).rejects.toThrow(/no-such-file/)
  })

  it('rebuilds in watch mode and leaves the last good bundle on a broken change', async () => {
    const entry = write(
      'watched.tsx',
      "import { defineApp, Text } from '@iii-dev/native-ui'\ndefineApp({ pages: { root: () => <Text>one</Text> } })\n",
    )
    const outfile = join(dir, 'watched.js')
    const lines: string[] = []
    const log = {
      info: (m: string) => lines.push(m),
      warn: (m: string) => lines.push(m),
      error: (m: string) => lines.push(m),
    }
    const watcher = await buildNativeUi({ entry, outfile, ns: 'demo', watch: true, log })
    const until = async (check: () => boolean) => {
      for (let i = 0; i < 100 && !check(); i++) await new Promise((r) => setTimeout(r, 50))
      return check()
    }
    try {
      expect(await until(() => existsSync(outfile) && readFileSync(outfile, 'utf8').includes('one'))).toBe(true)
      writeFileSync(
        entry,
        "import { defineApp, Text } from '@iii-dev/native-ui'\ndefineApp({ pages: { root: () => <Text>two</Text> } })\n",
      )
      expect(await until(() => readFileSync(outfile, 'utf8').includes('two'))).toBe(true)
      writeFileSync(entry, "import { defineApp } from '@iii-dev/native-ui'\ndefineApp({ pages: {} })\n")
      expect(await until(() => lines.some((l) => l.includes('build failed')))).toBe(true)
      expect(readFileSync(outfile, 'utf8')).toContain('two')
    } finally {
      await watcher.stop()
    }
  })
})
