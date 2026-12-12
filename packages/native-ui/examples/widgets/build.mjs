// node examples/widgets/build.mjs [--watch] → examples/widgets/dist/widgets.js
// and the declarations next to it in dist/widgets.widgets.json (the ide copies
// both to its instrumented tests' assets)
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeUi } from '../../src/build.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const result = await buildNativeUi({
  entry: join(here, 'src/app.tsx'),
  outfile: join(here, 'dist/widgets.js'),
  ns: 'widgets',
  watch: process.argv.includes('--watch'),
})
if (result.sha256) console.log(`${result.outfile}: ${result.bytes} bytes, sha256 ${result.sha256}`)
if (result.widgetsFile) console.log(`${result.widgetsFile}: ${result.widgets.length} widgets`)
