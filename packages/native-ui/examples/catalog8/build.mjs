// node examples/catalog8/build.mjs [--watch] → examples/catalog8/dist/: catalog8.js, and fixtures.json with the moment its
// pages are about and what its functions answer, for a host's tests (the app copies both into the Android, Apple and
// desktop tests' resources)
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeUi } from '../../src/build.mjs'
import { answers, NOW } from './fixtures.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const dist = join(here, 'dist')
const result = await buildNativeUi({
  entry: join(here, 'src/app.tsx'),
  outfile: join(dist, 'catalog8.js'),
  ns: 'catalog8',
  // Every piece of catalogue 8 is in it, and it stays under limits.bundleWarnBytes.
  shortChildren: true,
  watch: process.argv.includes('--watch'),
})

mkdirSync(dist, { recursive: true })
writeFileSync(join(dist, 'fixtures.json'), `${JSON.stringify({ now: NOW, answers }, null, 2)}\n`)

if (result.sha256) console.log(`${result.outfile}: ${result.bytes} bytes, sha256 ${result.sha256}`)
