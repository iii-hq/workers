#!/usr/bin/env node
/**
 * Compiles every example app (examples/<id>.tsx) with buildNativeUi into public/bundles/<id>.js, the exact
 * bundles the previews run, and writes src/generated/examples.json: each example's source (shown verbatim on
 * its page), the catalogue it declares, and its bundle's size and hash. What the fake docs::shots::file
 * answers with goes to public/shots: the pages of shots/, and pictures of the SDK's example of catalogue 7.
 *
 * It also runs thumbs/app.tsx (the catalogue's thumbnails) in the SDK's test host and writes
 * src/generated/thumbs.json: each catalogue type's scene as a tree in named form, which the catalogue draws
 * with NativeUiStill (no VM in the browser). That part runs in both modes: the tests read the trees.
 *
 *   node scripts/build-examples.mjs               build the bundles (with the SDK's smoke run) and the JSON
 *   node scripts/build-examples.mjs --types-only  only the JSON, without bundles (what the typecheck needs)
 */

import { copyFile, cp, mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const examplesDir = join(root, 'examples')
const bundlesDir = join(root, 'public', 'bundles')
const shotsDir = join(root, 'public', 'shots')
/** Each picture's name here, and in the SDK's examples/catalog7/files. */
const PICTURES = { cart: 'cart', address: 'addr', pay: 'pay', done: 'done', 'pay-3': 'pay-before', 'pay-4': 'pay' }
const generated = join(root, 'src', 'generated', 'examples.json')
const typesOnly = process.argv.includes('--types-only')
const smoke = process.env.DOCS_EXAMPLES_SMOKE !== '0'
const NS = 'docs'

const ids = (await readdir(examplesDir))
  .filter((f) => f.endsWith('.tsx'))
  .map((f) => f.slice(0, -4))
  .sort()

/** What the generated JSON says of one example. */
async function describe(id) {
  const source = await readFile(join(examplesDir, `${id}.tsx`), 'utf8')
  const catalog = Number(/defineApp\(\{[\s\S]*?catalog:\s*(\d+)/.exec(source)?.[1] ?? 1)
  return { id, source, catalog, bytes: null, sha256: null }
}

const out = {}
for (const id of ids) out[id] = await describe(id)

if (!typesOnly) {
  const { buildNativeUi } = await import('@iii-dev/native-ui/build')
  await rm(bundlesDir, { recursive: true, force: true })
  await mkdir(bundlesDir, { recursive: true })
  await rm(shotsDir, { recursive: true, force: true })
  await cp(join(root, 'shots'), shotsDir, { recursive: true })
  const drawn = join(root, '..', 'native-ui', 'examples', 'catalog7', 'files')
  for (const [to, from] of Object.entries(PICTURES)) {
    await copyFile(join(drawn, `${from}.webp`), join(shotsDir, `${to}.webp`))
  }
  const problems = []
  const started = Date.now()
  // A few at a time: each smoke run starts a QuickJS VM.
  const queue = [...ids]
  const worker = async () => {
    for (let id = queue.shift(); id; id = queue.shift()) {
      const warnings = []
      const log = { info() {}, warn: (m) => warnings.push(String(m)), error: (m) => warnings.push(String(m)) }
      try {
        const result = await buildNativeUi({
          entry: join(examplesDir, `${id}.tsx`),
          outfile: join(bundlesDir, `${id}.js`),
          ns: NS,
          smoke,
          log,
        })
        out[id].bytes = result.bytes
        out[id].sha256 = result.sha256
        for (const w of [...result.warnings, ...warnings]) problems.push(`${id}: ${w}`)
      } catch (err) {
        problems.push(`${id}: ${err instanceof Error ? err.message : String(err)}`)
        out[id].failed = true
      }
    }
  }
  await Promise.all(Array.from({ length: 4 }, worker))
  const failed = ids.filter((id) => out[id].failed)
  for (const p of problems) console.warn(`  ! ${p}`)
  console.log(
    `native-ui-docs: ${ids.length - failed.length}/${ids.length} examples built into public/bundles in ${Date.now() - started} ms`,
  )
  if (failed.length) {
    console.error(`native-ui-docs: failed: ${failed.join(', ')}`)
    process.exit(1)
  }
}

/** Writes `file` unless it already holds `text` (a dev server watching it would reload for nothing). */
async function writeIfChanged(file, text) {
  await mkdir(dirname(file), { recursive: true })
  const before = await readFile(file, 'utf8').catch(() => '')
  if (before !== text) await writeFile(file, text)
}

await writeIfChanged(generated, `${JSON.stringify(out, null, 2)}\n`)
if (typesOnly) console.log(`native-ui-docs: ${ids.length} example sources in src/generated/examples.json`)

// ── The catalogue's thumbnails ──────────────────────────────────────────────

{
  const { buildNativeUi } = await import('@iii-dev/native-ui/build')
  const { createTestHost } = await import('@iii-dev/native-ui/testing')
  const catalog = JSON.parse(await readFile(new URL(import.meta.resolve('@iii-dev/native-ui/catalog.json')), 'utf8'))
  const tmp = await mkdtemp(join(tmpdir(), 'native-ui-thumbs-'))
  const outfile = join(tmp, 'thumbs.js')
  const quiet = { info() {}, warn() {}, error() {} }
  try {
    await buildNativeUi({ entry: join(root, 'thumbs', 'app.tsx'), outfile, ns: NS, smoke: false, log: quiet })
    const host = await createTestHost({ bundle: await readFile(outfile, 'utf8'), ns: NS })
    const clockPage = await host.mount('root')
    const clockText = host.tree(clockPage)?.slots?.children?.[0]?.props?.text
    await host.unmount(clockPage)
    const thumbs = {}
    for (const page of host.ready.pages) {
      if (!page.name.startsWith('thumb-') || page.name === 'thumb-clock') continue
      const inst = await host.mount(page.name)
      await host.settle()
      const tree = host.tree(inst)
      thumbs[page.name.slice('thumb-'.length)] = { place: tree?.type === 'Page' ? 'page' : 'inline', tree }
      await host.unmount(inst)
    }
    const problems = [...host.violations, ...host.exceptions.map((e) => `${e.where}: ${e.message}`)]
    host.dispose()
    const clock = Number(clockText)
    if (!Number.isFinite(clock)) problems.push(`thumb-clock reads ${JSON.stringify(clockText)}, not a time`)
    const missing = catalog.types.map((t) => t.name).filter((name) => !thumbs[name])
    if (missing.length) problems.push(`no thumbnail for ${missing.join(', ')} (thumbs/app.tsx)`)
    if (problems.length) {
      for (const p of problems) console.error(`  ! thumbs: ${p}`)
      process.exit(1)
    }
    await writeIfChanged(join(root, 'src', 'generated', 'thumbs.json'), `${JSON.stringify({ clock, thumbs })}\n`)
    console.log(`native-ui-docs: ${Object.keys(thumbs).length} thumbnails in src/generated/thumbs.json`)
  } finally {
    await rm(tmp, { recursive: true, force: true })
  }
}
