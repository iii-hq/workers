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
 * Every dist file must stay under the console's 8 MiB per-asset cap — the
 * build prints sizes and fails past the cap. The vendor bundles change only
 * when dependencies do, so they build once, before the page (which `--watch`
 * then keeps rebuilding).
 */

import { statSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'
import esbuild from 'esbuild'

const SIZE_CAP = 8 * 1024 * 1024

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

/**
 * The places where excalidraw reaches outside the scene, each replaced by a
 * name from src/freeform/guard.tsx. The patterns follow the pinned version's
 * minified code, so a bump that moves one stops the build instead of quietly
 * opening it again.
 */
const EXCALIDRAW_GUARDS = [
  // The frame of an `iframe` or `embeddable` element.
  { name: 'frame', find: /\("iframe",\{ref:/g, put: '(CanvasFrame,{ref:' },
  // A picture of the scene, on the board and in a PNG.
  {
    name: 'picture',
    find: /(new Image;[^;]{0,80}\.src=)([\w$]+)\}/g,
    put: '$1canvasPicture($2)}',
  },
  // The same picture in an SVG.
  {
    name: 'picture in an svg',
    find: /\.setAttribute\("href",([\w$]+\.dataURL)\)/g,
    put: '.setAttribute("href",canvasPicture($1))',
  },
  // An embed in an SVG is a link, never a frame: the library's dialog puts
  // that SVG in the page.
  { name: 'embed in an svg', find: /[\w$]+\.renderEmbeddables===!1\|\|/g, put: '!0||' },
  // The pictures of pasted HTML.
  {
    name: 'pasted picture',
    find: /fetch(\([\w$]+\)\}catch\{throw new Error\("Error: failed to fetch image")/g,
    put: 'canvasFetchPicture$1',
  },
]

const guardExcalidraw = {
  name: 'guard-excalidraw',
  setup(build) {
    const found = new Map()
    build.onStart(() => found.clear())
    build.onLoad(
      { filter: /@excalidraw\/excalidraw\/dist\/prod\/[^/]+\.js$/ },
      async ({ path }) => {
        let contents = await readFile(path, 'utf8')
        for (const { name, find, put } of EXCALIDRAW_GUARDS) {
          found.set(name, (found.get(name) ?? 0) + (contents.match(find)?.length ?? 0))
          contents = contents.replace(find, put)
        }
        return { contents, loader: 'js' }
      },
    )
    build.onEnd(() => ({
      errors: EXCALIDRAW_GUARDS.filter(({ name }) => found.get(name) !== 1).map(
        ({ name }) => ({
          text: `excalidraw changed: "${name}" is in ${found.get(name) ?? 0} places, not 1 (EXCALIDRAW_GUARDS)`,
        }),
      ),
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
  },
  plugins: [stubExcalidrawLocales, guardExcalidraw, mermaidOutside],
  inject: ['src/freeform/guard.tsx'],
  logLevel: 'info',
}

await esbuild.build(mermaidOptions)
await esbuild.build(freeformOptions)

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
