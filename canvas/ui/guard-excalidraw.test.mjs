import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { expect, it } from 'vitest'

import { buildGuarded } from './guard-excalidraw.mjs'

it('writes no file when a line moved or was copied', async () => {
  const folder = await mkdtemp(path.join(tmpdir(), 'canvas-guard-'))
  const prod = path.join(folder, 'node_modules/@excalidraw/excalidraw/dist/prod')
  await mkdir(prod, { recursive: true })
  const entry = path.join(prod, 'index.js')
  await writeFile(entry, 'h("iframe",{ref:1});h("iframe",{ref:2})')
  const outfile = path.join(folder, 'freeform.js')

  const built = buildGuarded({ entryPoints: [entry], outfile, plugins: [], logLevel: 'silent' })

  await expect(built).rejects.toThrow(/"frame" is in 2 places, not 1/)
  await expect(built).rejects.toThrow(/"library drawing" is in 0 places, not 2/)
  expect(existsSync(outfile)).toBe(false)
  await rm(folder, { recursive: true })
})
