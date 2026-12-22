/**
 * Build the worker's four console assets:
 *
 *   page.tsx          → dist/page.js     (a `script` asset)
 *   styles.css        → dist/styles.css  (a `style` asset)
 *   mermaid-entry.ts  → dist/mermaid.js  (a `script` asset, vendor bundle)
 *   freeform-entry.ts → dist/freeform.js (a `script` asset, vendor bundle)
 *
 * page.js + styles.css go through the shared driver (externals, scoping and
 * size checks). The vendor bundles are self-contained ES modules the page
 * lazily imports through src/lib/loaders.ts:
 *   - mermaid.js bundles ALL of mermaid (no externals — mermaid never touches
 *     React) + the mermaid→excalidraw converter, and re-exports their API.
 *   - freeform.js bundles @excalidraw/excalidraw with ONLY the react family
 *     external (excalidraw must render in the console's React tree), plus the
 *     excalidraw stylesheet as a text export the runtime injects once.
 * Both default-export a no-op setup(): the console eagerly import()s every
 * `script` asset and calls its default export.
 *
 * The fonts the whiteboard draws with are files of their own, in
 * dist/files/excalidraw-<version>/: src/ui.rs serves them, and the ADE hands
 * them out at `<base>/ui-files/canvas/…`.
 *
 * Every dist file must stay under the console's 8 MiB per-asset cap — the
 * build prints sizes and fails past the cap. The vendor bundles change only
 * when dependencies do, so they build once, before the page (which `--watch`
 * then keeps rebuilding).
 */

import { copyFileSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'
import esbuild from 'esbuild'

import { buildGuarded } from './guard-excalidraw.mjs'

const SIZE_CAP = 8 * 1024 * 1024

const EXCALIDRAW = 'node_modules/@excalidraw/excalidraw'
const { version } = JSON.parse(readFileSync(`${EXCALIDRAW}/package.json`, 'utf8'))
/** The version is in the path: some fonts have no hash in their names, and the
    browser keeps the files for good. */
const FILES = `excalidraw-${version}/`
/** Where the ADE hands them out, from its base. */
const FILES_URL = `ui-files/canvas/${FILES}`

const mermaidOptions = {
  entryPoints: ['mermaid-entry.ts'],
  outfile: 'dist/mermaid.js',
  bundle: true,
  format: 'esm',
  minify: true,
  define: { 'process.env.NODE_ENV': '"production"' },
  logLevel: 'info',
}

/**
 * Excalidraw dynamically imports one translation file per language; bundling
 * inlines ALL of them (~1.6 MiB) and pushed freeform.js to 99.9% of the 8 MiB
 * cap. The console renders excalidraw with its default English strings, so
 * every locale file becomes an empty module (excalidraw treats missing keys
 * as en fallbacks).
 */
const stubExcalidrawLocales = {
  name: 'stub-excalidraw-locales',
  setup(build) {
    build.onLoad(
      { filter: /@excalidraw\/excalidraw\/dist\/prod\/locales\/.*\.js$/ },
      () => ({ contents: 'export default {}', loader: 'js' }),
    )
  },
}

/** The editor's own type (its buttons and menus) is in its stylesheet. */
const stylesheetFonts = {
  name: 'stylesheet-fonts',
  setup(build) {
    build.onLoad({ filter: /@excalidraw\/excalidraw\/dist\/prod\/index\.css$/ }, (file) => ({
      contents: readFileSync(file.path, 'utf8').replaceAll('url("./fonts/', `url("./${FILES_URL}fonts/`),
      loader: 'text',
    }))
  },
}

/** The board's Mermaid runs where the page's does (src/freeform/mermaid.ts). */
const mermaidOutside = {
  name: 'mermaid-outside',
  setup(build) {
    build.onResolve({ filter: /^@excalidraw\/mermaid-to-excalidraw$/ }, () => ({
      path: fileURLToPath(new URL('src/freeform/mermaid.ts', import.meta.url)),
    }))
  },
}

const freeformOptions = {
  entryPoints: ['freeform-entry.ts'],
  outfile: 'dist/freeform.js',
  bundle: true,
  format: 'esm',
  jsx: 'automatic',
  minify: true,
  external: ['react', 'react-dom', 'react/jsx-runtime', 'react-dom/client'],
  // Excalidraw's CJS interior reaches the react externals through require()
  // calls that survive into the ESM output as esbuild's __require — which
  // throws "Dynamic require of \"react\" is not supported" at runtime. A
  // module-scoped `require` resolving the externals from the console's
  // import map satisfies esbuild's typeof-require fallback.
  banner: {
    js: [
      'import * as __shim_react from "react";',
      'import * as __shim_react_dom from "react-dom";',
      'import * as __shim_react_dom_client from "react-dom/client";',
      'import * as __shim_jsx from "react/jsx-runtime";',
      'var require = (m) => {',
      '  const shims = { react: __shim_react, "react-dom": __shim_react_dom,',
      '    "react-dom/client": __shim_react_dom_client, "react/jsx-runtime": __shim_jsx };',
      '  if (m in shims) return shims[m];',
      '  throw new Error("freeform bundle: unshimmed require of " + m);',
      '};',
    ].join('\n'),
  },
  // The excalidraw package gates its "." and "./index.css" exports behind
  // development/production conditions (index.css has no default), so the
  // condition must be explicit.
  conditions: ['production'],
  loader: {
    '.css': 'text',
    '.woff2': 'dataurl',
    '.woff': 'dataurl',
    '.ttf': 'dataurl',
  },
  define: {
    'process.env.NODE_ENV': '"production"',
    'process.env.IS_PREACT': '"false"',
    EXCALIDRAW_FILES: JSON.stringify(FILES_URL),
  },
  plugins: [stubExcalidrawLocales, stylesheetFonts, mermaidOutside],
  inject: ['src/freeform/guard.tsx'],
  logLevel: 'info',
}

/** The fonts freeform.js names, and no other: guard-excalidraw.mjs leaves out
    the ones the worker doesn't carry. */
function copyFonts() {
  rmSync('dist/files', { recursive: true, force: true })
  const names = readFileSync('dist/freeform.js', 'utf8').matchAll(/fonts\/[\w-]+\/[\w-]+\.woff2/g)
  let bytes = 0
  for (const name of new Set([...names].map(([name]) => name))) {
    const file = `dist/files/${FILES}${name}`
    mkdirSync(path.dirname(file), { recursive: true })
    copyFileSync(`${EXCALIDRAW}/dist/prod/${name}`, file)
    bytes += statSync(file).size
  }
  console.log(`dist/files: ${bytes} bytes of fonts`)
}

await esbuild.build(mermaidOptions)
await buildGuarded(freeformOptions)
copyFonts()

let overCap = false
for (const file of ['dist/mermaid.js', 'dist/freeform.js']) {
  const bytes = statSync(file).size
  const mib = (bytes / (1024 * 1024)).toFixed(2)
  const verdict = bytes < SIZE_CAP ? 'ok' : 'OVER THE 8 MiB CONSOLE CAP'
  console.log(`${file}: ${bytes} bytes (${mib} MiB) — ${verdict}`)
  if (bytes >= SIZE_CAP) overCap = true
}
if (overCap) {
  console.error('one or more assets exceed the console 8 MiB per-asset cap')
  process.exit(1)
}

await buildWorkerUi({ scope: 'canvas', lint: { strict: true } })
