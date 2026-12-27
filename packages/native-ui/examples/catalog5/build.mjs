// node examples/catalog5/build.mjs [--watch] → examples/catalog5/dist/catalog5.js
// (the ide copies it into the Android, Apple and desktop tests' resources)
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeUi } from '../../src/build.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const result = await buildNativeUi({
  entry: join(here, 'src/app.tsx'),
  outfile: join(here, 'dist/catalog5.js'),
  ns: 'catalog5',
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`${result.outfile}: ${result.bytes} bytes, sha256 ${result.sha256}`)
