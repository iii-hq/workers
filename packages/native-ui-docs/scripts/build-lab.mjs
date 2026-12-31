#!/usr/bin/env node
/**
 * Builds public/lab/lab.js, the worker behind the playground: Babel, the SDK's script, the SDK's test host and
 * QuickJS as WebAssembly, in one file that opens no connection. Writes src/generated/lab.json with its size and
 * hash (the hash goes in its URL).
 *
 *   node scripts/build-lab.mjs               build the worker and the JSON
 *   node scripts/build-lab.mjs --types-only  only a JSON where there is none (what the typecheck needs)
 */

import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { nativeUiPlugin } from '@iii-dev/native-ui/build'
import esbuild from 'esbuild'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const sdk = dirname(createRequire(import.meta.url).resolve('@iii-dev/native-ui/catalog.json'))
export const NS = 'demo'

/** lab/runtime.ts as the script that runs before an app, and the names it exports. */
export async function buildRuntime({ minify = true } = {}) {
  const common = {
    bundle: true,
    write: false,
    target: 'es2020',
    platform: 'neutral',
    conditions: ['browser', 'production'],
    mainFields: ['module', 'main'],
    define: { 'process.env.NODE_ENV': '"production"', __IIIUI_NS__: JSON.stringify(NS) },
    legalComments: 'none',
    logLevel: 'error',
    plugins: [nativeUiPlugin()],
  }
  const made = await esbuild.build({
    ...common,
    entryPoints: [join(root, 'lab', 'runtime.ts')],
    format: 'iife',
    minify,
  })
  // The names, from the module itself: esbuild lists the exports of an entry point.
  const { metafile } = await esbuild.build({
    ...common,
    entryPoints: [join(sdk, 'src', 'index.ts')],
    format: 'esm',
    metafile: true,
    outfile: 'names.js',
  })
  const names = Object.values(metafile.outputs)[0].exports.sort()
  return { runtime: made.outputFiles[0].text, names }
}

/** The few things of Node that Babel and the test host name: none is used for what the lab asks of them. */
function browserPlugin({ runtime, names, catalog }) {
  const virtual = (contents, loader = 'js') => ({ contents, loader, resolveDir: join(root, 'lab') })
  return {
    name: 'iii-lab-browser',
    setup(build) {
      build.onResolve({ filter: /^lab:/ }, (a) => ({ path: a.path, namespace: 'lab' }))
      build.onLoad({ filter: /^lab:runtime$/, namespace: 'lab' }, () => virtual(runtime, 'text'))
      build.onLoad({ filter: /^lab:names$/, namespace: 'lab' }, () => virtual(JSON.stringify(names), 'json'))
      build.onResolve({ filter: /^quickjs-emscripten$/ }, () => ({ path: join(root, 'lab', 'quickjs.mjs') }))
      build.onLoad({ filter: /\.wasm$/ }, async (a) => ({ contents: await readFile(a.path), loader: 'binary' }))
      build.onResolve({ filter: /^(node:)?(fs|path|url|os|module|process|v8|tty|assert|util|buffer)$/ }, (a) => ({
        path: a.path.replace('node:', ''),
        namespace: 'node-shim',
      }))
      build.onLoad({ filter: /.*/, namespace: 'node-shim' }, ({ path }) => {
        // The test host reads its catalogue from disk, once, as it loads.
        if (path === 'fs')
          return virtual(`const catalog = ${JSON.stringify(catalog)}
            export const readFileSync = () => catalog
            export const existsSync = () => false
            export default { readFileSync, existsSync }`)
        // Only for the bytes of recordings and files, which an app of the lab has none of.
        if (path === 'buffer')
          return virtual(`export const Buffer = {
            byteLength: (text) => new TextEncoder().encode(text).length,
            from: () => { throw new Error('files are not available in the lab') },
            alloc: () => { throw new Error('files are not available in the lab') },
          }`)
        // Babel makes the file's name absolute before anything else.
        if (path === 'path')
          return virtual(`const last = (p) => String(p).split('/').pop()
            const path = {
              sep: '/',
              resolve: (...p) => p.filter(Boolean).pop() ?? '/',
              join: (...p) => p.join('/'),
              dirname: (p) => String(p).split('/').slice(0, -1).join('/') || '/',
              basename: (p, ext) => (ext && last(p).endsWith(ext) ? last(p).slice(0, -ext.length) : last(p)),
              extname: (p) => /\\.[^.]*$/.exec(last(p))?.[0] ?? '',
              relative: (_, to) => to,
              isAbsolute: (p) => String(p).startsWith('/'),
            }
            module.exports = { ...path, posix: path }`)
        if (path === 'assert')
          return virtual(`module.exports = (ok, message) => {
            if (!ok) throw new Error(message ?? 'assertion failed')
          }`)
        return virtual('module.exports = {}')
      })
    },
  }
}

export async function buildLab() {
  const started = Date.now()
  const { runtime, names } = await buildRuntime()
  const catalog = await readFile(join(sdk, 'catalog.json'), 'utf8')
  const out = await esbuild.build({
    entryPoints: [join(root, 'lab', 'worker.mjs')],
    bundle: true,
    write: false,
    format: 'iife',
    platform: 'browser',
    target: 'es2022',
    minify: true,
    legalComments: 'none',
    logLevel: 'error',
    banner: { js: 'var process = { env: {}, cwd: function () { return "/" }, platform: "browser", versions: {} };' },
    define: { 'process.env.NODE_ENV': '"production"', global: 'globalThis', 'import.meta.url': '"file:///lab.js"' },
    plugins: [browserPlugin({ runtime, names, catalog })],
  })
  const text = out.outputFiles[0].text
  const dir = join(root, 'public', 'lab')
  await rm(dir, { recursive: true, force: true })
  await mkdir(dir, { recursive: true })
  await writeFile(join(dir, 'lab.js'), text)
  const sha256 = createHash('sha256').update(text).digest('hex')
  await mkdir(join(root, 'src', 'generated'), { recursive: true })
  await writeFile(
    join(root, 'src', 'generated', 'lab.json'),
    `${JSON.stringify({ sha256, bytes: Buffer.byteLength(text), runtimeBytes: Buffer.byteLength(runtime) }, null, 2)}\n`,
  )
  console.log(
    `native-ui-docs: public/lab/lab.js, ${(text.length / 1048576).toFixed(1)} MiB (the SDK's script is ${Math.round(runtime.length / 1024)} KiB) in ${Date.now() - started} ms`,
  )
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const json = join(root, 'src', 'generated', 'lab.json')
  if (!process.argv.includes('--types-only')) await buildLab()
  else if (!existsSync(json)) {
    await mkdir(dirname(json), { recursive: true })
    await writeFile(json, `${JSON.stringify({ sha256: '', bytes: 0, runtimeBytes: 0 }, null, 2)}\n`)
  }
}
