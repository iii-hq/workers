// node examples/catalog7/build.mjs [--watch] → examples/catalog7/dist/: catalog7.js, and what its functions answer, for a
// host's tests: fixtures.json and files/ (the app copies all three into the Android, Apple and desktop tests' resources)
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeUi } from '../../src/build.mjs'
import { answers, errors, FN, files, fixed, never } from './fixtures.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const dist = join(here, 'dist')
const result = await buildNativeUi({
  entry: join(here, 'src/app.tsx'),
  outfile: join(dist, 'catalog7.js'),
  ns: 'catalog7',
  watch: process.argv.includes('--watch'),
})

rmSync(join(dist, 'files'), { recursive: true, force: true })
mkdirSync(join(dist, 'files'), { recursive: true })
for (const [name, { bytes }] of Object.entries(files)) writeFileSync(join(dist, 'files', name), bytes)
const listed = Object.fromEntries(
  Object.entries(files).map(([name, f]) => [name, { mime: f.mime, size: f.bytes.length }]),
)
const fixtures = { file: { fn: FN.file, files: listed, errors, fixed, never }, answers }
writeFileSync(join(dist, 'fixtures.json'), `${JSON.stringify(fixtures, null, 2)}\n`)

if (result.sha256) console.log(`${result.outfile}: ${result.bytes} bytes, sha256 ${result.sha256}`)
