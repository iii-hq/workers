#!/usr/bin/env node
/**
 * Compiles every example app (examples/<id>.tsx) with buildNativeUi into public/bundles/<id>.js, the exact
 * bundles the previews run, and writes src/generated/examples.json: each example's source (shown verbatim on
 * its page), the catalogue it declares, and its bundle's size and hash.
 *
 *   node scripts/build-examples.mjs               build the bundles (with the SDK's smoke run) and the JSON
 *   node scripts/build-examples.mjs --types-only  only the JSON, without bundles (what the typecheck needs)
 */

import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const examplesDir = join(root, 'examples')
const bundlesDir = join(root, 'public', 'bundles')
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

// Unchanged content is not rewritten (a dev server watching it would reload for nothing).
const text = `${JSON.stringify(out, null, 2)}\n`
await mkdir(dirname(generated), { recursive: true })
const before = await readFile(generated, 'utf8').catch(() => '')
if (before !== text) await writeFile(generated, text)
if (typesOnly) console.log(`native-ui-docs: ${ids.length} example sources in src/generated/examples.json`)
