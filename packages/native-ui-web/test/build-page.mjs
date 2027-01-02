// node test/build-page.mjs <entry> <outfile.js>: a page's script and, beside it, its styles (.css), with esbuild, which
// is the SDK's (and cannot run inside a jsdom test environment).
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'

const { build } = createRequire(fileURLToPath(import.meta.resolve('@iii-dev/native-ui/build')))('esbuild')
const [entry, outfile] = process.argv.slice(2)
await build({
  entryPoints: [entry],
  outfile,
  bundle: true,
  format: 'iife',
  platform: 'browser',
  jsx: 'automatic',
  define: { 'process.env.NODE_ENV': '"production"' },
  logLevel: 'error',
})
