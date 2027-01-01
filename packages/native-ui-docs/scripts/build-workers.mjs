#!/usr/bin/env node
/**
 * The apps of the workers page: each worker's own native-ui app (`<worker>/native-ui/src/app.tsx`, the one it
 * embeds) into public/workers/<id>.js, and its test world (`<worker>/native-ui/test/fake.ts`: the worker in
 * memory, over made-up data) into public/workers/<id>.sim.js, for the browser (showcase/workers/<id>.ts says how
 * it starts and what a visitor can make happen). Nothing here is a copy: a change to a worker's app is a change to
 * its page.
 *
 *   node scripts/build-workers.mjs               build the apps, their worlds and the JSON
 *   node scripts/build-workers.mjs --types-only  only a JSON where there is none (what the typecheck needs)
 */

import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { checkBundle, nativeUiPlugin } from '@iii-dev/native-ui/build'
import { build } from 'esbuild'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const repo = join(root, '..', '..')
const out = join(root, 'public', 'workers')
/** A worker's folder says its app's size limit; the biggest app of this repository fits in this one. */
const FAIL_BYTES = 512 * 1024

/** The files the worlds read from disk, by worker. */
const FILES = {
  github: ['github/native-ui/test/day.json'],
  kanban: ['board', 'overview', 'overview-project'].map((f) => `kanban/tests/fixtures/${f}.json`),
}

const ids = (await readdir(join(root, 'showcase', 'workers'))).map((f) => f.replace(/\.ts$/, '')).sort()

/** The app imports `solid-js` from its own folder, which this package's install doesn't fill: the SDK's is the same. */
const solid = {
  name: 'one-solid',
  setup(b) {
    b.onResolve({ filter: /^solid-js($|\/)/ }, (args) =>
      args.pluginData === 'sdk'
        ? undefined
        : b.resolve(args.path, {
            kind: args.kind,
            resolveDir: join(repo, 'packages', 'native-ui', 'src'),
            pluginData: 'sdk',
          }),
    )
  },
}

async function buildApp(id) {
  const result = await build({
    entryPoints: [join(repo, id, 'native-ui', 'src', 'app.tsx')],
    bundle: true,
    write: false,
    format: 'iife',
    target: 'es2020',
    platform: 'neutral',
    conditions: ['browser', 'production'],
    mainFields: ['module', 'main'],
    minify: true,
    define: { 'process.env.NODE_ENV': '"production"', __IIIUI_NS__: JSON.stringify(id) },
    legalComments: 'none',
    logLevel: 'silent',
    plugins: [solid, nativeUiPlugin()],
  })
  const source = result.outputFiles[0].text
  const { bytes, ready } = await checkBundle(source, { ns: id, failBytes: FAIL_BYTES })
  await writeFile(join(out, `${id}.js`), source)
  return { bytes, catalog: ready?.catalog ?? 1, sha256: createHash('sha256').update(source).digest('hex') }
}

/** What a test imports and a browser has not. */
const testing = (id) => ({
  name: 'test-world',
  setup(b) {
    const stage = join(root, 'showcase', 'stage.ts')
    b.onResolve({ filter: /^@iii-dev\/native-ui\/testing$/ }, () => ({ path: stage }))
    b.onResolve({ filter: /^(vitest|node:fs)$/ }, (args) => ({ path: args.path, namespace: 'shim' }))
    b.onLoad({ filter: /.*/, namespace: 'shim' }, async (args) => {
      if (args.path === 'vitest') return { contents: 'export const inject = () => ""' }
      const files = await Promise.all(
        (FILES[id] ?? []).map(async (f) => [`/${f}`, await readFile(join(repo, f), 'utf8')]),
      )
      return {
        contents: `const files = ${JSON.stringify(Object.fromEntries(files))}
          export const readFileSync = (url) => {
            const text = files[url.pathname]
            if (text === undefined) throw new Error('no such file here: ' + url.pathname)
            return text
          }`,
      }
    })
    // A world finds its files by where it is.
    b.onLoad({ filter: /[\\/]native-ui[\\/]test[\\/]\w+\.ts$/ }, async (args) => ({
      contents: (await readFile(args.path, 'utf8')).replaceAll(
        'import.meta.url',
        JSON.stringify(`file:///${relative(repo, args.path).replaceAll('\\', '/')}`),
      ),
      loader: 'ts',
      resolveDir: dirname(args.path),
    }))
  },
})

/** The two things the worlds ask of Node's Buffer. */
const BUFFER = `const Buffer = {
  compare: (a, b) => { for (let i = 0; i < a.length && i < b.length; i++) if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1; return Math.sign(a.length - b.length) },
  from: (bytes) => ({ toString: () => btoa(Array.from(bytes, (c) => String.fromCharCode(c)).join('')) }),
};`

async function buildSim(id) {
  const result = await build({
    entryPoints: [join(root, 'showcase', 'workers', `${id}.ts`)],
    bundle: true,
    write: false,
    format: 'esm',
    target: 'es2022',
    platform: 'browser',
    minify: true,
    banner: { js: BUFFER },
    legalComments: 'none',
    logLevel: 'silent',
    plugins: [solid, testing(id)],
  })
  const source = result.outputFiles[0].text
  await writeFile(join(out, `${id}.sim.js`), source)
  return createHash('sha256').update(source).digest('hex')
}

export async function buildWorkers() {
  const started = Date.now()
  await rm(out, { recursive: true, force: true })
  await mkdir(out, { recursive: true })
  const made = {}
  const failed = []
  for (const id of ids) {
    try {
      const app = await buildApp(id)
      made[id] = { ...app, sim: await buildSim(id) }
    } catch (err) {
      failed.push(`${id}: ${err instanceof Error ? err.message : String(err)}`)
    }
  }
  if (failed.length) throw new Error(`native-ui-docs: the workers' apps did not build:\n  ${failed.join('\n  ')}`)
  const file = join(root, 'src', 'generated', 'workers.json')
  const text = `${JSON.stringify(made, null, 2)}\n`
  if ((await readFile(file, 'utf8').catch(() => '')) !== text) {
    await mkdir(dirname(file), { recursive: true })
    await writeFile(file, text)
  }
  console.log(`native-ui-docs: ${ids.length} workers' apps in public/workers in ${Date.now() - started} ms`)
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const json = join(root, 'src', 'generated', 'workers.json')
  if (!process.argv.includes('--types-only')) await buildWorkers()
  else if (!existsSync(json)) {
    const none = Object.fromEntries(ids.map((id) => [id, { bytes: 0, catalog: 1, sha256: '', sim: '' }]))
    await mkdir(dirname(json), { recursive: true })
    await writeFile(json, `${JSON.stringify(none, null, 2)}\n`)
  }
}
