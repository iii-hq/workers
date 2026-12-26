/** The build doesn't trust `shareStrings`: a bundle that isn't the same program with its strings back is no bundle. */
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, expect, it, vi } from 'vitest'
import { buildNativeUi } from '../src/build.mjs'
import { pkg } from './helpers'

let spoil = (source: string) => source
vi.mock('../src/shared-strings.mjs', async (load) => {
  const real = await load<typeof import('../src/shared-strings.mjs')>()
  return {
    ...real,
    shareStrings: (bundle: string) => {
      const { source, names } = real.shareStrings(bundle)
      return { source: spoil(source), names }
    },
  }
})

const dir = mkdtempSync(join(tmpdir(), 'native-ui-strings-'))
afterAll(() => rmSync(dir, { recursive: true, force: true }))

it('fails, and leaves the file as it was', async () => {
  const outfile = join(dir, 'app.js')
  const build = () =>
    buildNativeUi({ entry: join(pkg, 'test/fixtures/tags.tsx'), outfile, ns: 'demo', shareStrings: true, watch: false })
  spoil = (source) => source.replace(/\{var ([\w$]+)=/, '{var $1=1,$1=')
  await expect(build()).rejects.toThrow(/not the same program with its strings back/)
  expect(existsSync(outfile)).toBe(false)
  spoil = (source) => source
  await build()
  const good = readFileSync(outfile, 'utf8')
  spoil = (source) => `${source}(`
  await expect(build()).rejects.toThrow(/doesn't parse/)
  expect(readFileSync(outfile, 'utf8')).toBe(good)
})
