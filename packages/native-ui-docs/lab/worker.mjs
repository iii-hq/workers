/**
 * The lab, in a Web Worker: source in, a bundle and what became of it out. It holds everything it needs (Babel,
 * the SDK's script, QuickJS in WebAssembly, the catalogue) and opens no connection.
 *
 *   { id, source, theme? }  →  { id, ok, bundle?, problems, warnings, outline, nodes, ms }
 */

import SDK_NAMES from 'lab:names'
import RUNTIME from 'lab:runtime'
import CATALOG from '@iii-dev/native-ui/catalog.json'
import { checkBundle } from './check.mjs'
import { CompileError, compileApp } from './compile.mjs'

const NS = 'demo'

async function run({ source, theme }) {
  const started = performance.now()
  let compiled
  try {
    compiled = compileApp(source, { catalog: CATALOG, runtime: RUNTIME, sdkNames: SDK_NAMES })
  } catch (err) {
    const problems = err instanceof CompileError ? err.problems : [String(err?.message ?? err)]
    return {
      ok: false,
      stage: 'compile',
      problems,
      warnings: [],
      outline: '',
      nodes: 0,
      ms: performance.now() - started,
    }
  }
  const compiledAt = performance.now()
  const checked = await checkBundle(compiled.bundle, { ns: NS, env: { theme: theme ?? 'dark', platform: 'web' } })
  return {
    ...checked,
    stage: 'run',
    bundle: compiled.bundle,
    bytes: compiled.bundle.length - RUNTIME.length,
    warnings: [...compiled.warnings, ...checked.warnings],
    compileMs: compiledAt - started,
    ms: performance.now() - started,
  }
}

self.addEventListener('message', async ({ data }) => {
  if (!data || typeof data.id !== 'number') return
  try {
    self.postMessage({ id: data.id, ...(await run(data)) })
  } catch (err) {
    const problems = [err instanceof Error ? err.message : String(err)]
    self.postMessage({ id: data.id, ok: false, stage: 'lab', problems, warnings: [], outline: '', nodes: 0, ms: 0 })
  }
})
self.postMessage({ ready: true })
