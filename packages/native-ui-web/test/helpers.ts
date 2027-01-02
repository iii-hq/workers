/**
 * Test plumbing: an in-process VM (a `node:vm` context with the globals a
 * native-ui VM has, delivering asynchronously like a Web Worker), bundles
 * built from TSX with the SDK's `buildNativeUi`, and `settle`.
 */

import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import vm from 'node:vm'
import type { VmFactory } from '../src/host/vm'

/** A bundle in a `node:vm` context: `__host_send`, console, timers, microtasks; messages hop like a worker's. */
export const createInlineVm: VmFactory = (bundle, onMessage, options) => {
  let alive = true
  const post: typeof onMessage = (m) => {
    setTimeout(() => alive && onMessage(m), 0)
  }
  const show = (v: unknown) =>
    typeof v === 'string' ? v : v instanceof Error ? `${v.name}: ${v.message}` : JSON.stringify(v)
  const logger =
    (level: number) =>
    (...args: unknown[]) =>
      post({ t: 'log', level, text: args.map(show).join(' ') })
  const t0 = performance.now()
  const context = vm.createContext({
    console: { debug: logger(0), log: logger(1), info: logger(1), warn: logger(2), error: logger(3) },
    performance: { now: () => performance.now() - t0 },
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    queueMicrotask,
    __host_send: (entries: unknown) => {
      if (!Array.isArray(entries)) throw new TypeError('__host_send takes the array of entries')
      const text = JSON.stringify(entries)
      if (text.length > options.maxMessageBytes) throw new RangeError('__host_send: too large')
      post({ t: 'send', text })
    },
  })
  // As the worker's bootstrap does it (WebHostOptions.now).
  if (options.clockShift) {
    vm.runInContext(
      `{
        const RealDate = Date
        globalThis.Date = class Date extends RealDate {
          constructor(...args) { args.length ? super(...args) : super(RealDate.now() + ${options.clockShift}) }
          static now() { return RealDate.now() + ${options.clockShift} }
        }
      }`,
      context,
    )
  }
  setTimeout(() => {
    try {
      vm.runInContext(bundle, context, { filename: 'native.js' })
      // After the load's microtasks, where the SDK sends ready.
      setTimeout(() => post({ t: 'loaded' }), 0)
    } catch (err) {
      post({ t: 'fail', kind: 'load', message: show(err) })
    }
  }, 0)
  return {
    deliver: (text) =>
      setTimeout(() => {
        if (!alive) return
        try {
          ;(context.__vm_receive as (s: string) => void)(text)
        } catch (err) {
          post({ t: 'exception', where: 'deliver', message: show(err) })
        }
      }, 0),
    ping: (seq) => post({ t: 'pong', seq }),
    terminate: () => {
      alive = false
    },
  }
}

/** Waits until the VM and the host have gone quiet (a few macrotask hops). */
export async function settle(rounds = 12): Promise<void> {
  for (let i = 0; i < rounds; i++) await new Promise((r) => setTimeout(r, 1))
}

const cache = new Map<string, string>()
const builder = join(dirname(fileURLToPath(import.meta.url)), 'build-bundle.mjs')

/** buildNativeUi in a child process (esbuild refuses to run in a jsdom environment). */
function build(entry: string, outfile: string, ns: string): void {
  execFileSync(process.execPath, [builder, entry, outfile, ns], { stdio: ['ignore', 'ignore', 'pipe'] })
}

/** Builds a TSX app (its source text) into a bundle with buildNativeUi; cached per source. */
export async function bundleOf(source: string, ns = 'test'): Promise<string> {
  const key = `${ns}\n${source}`
  const hit = cache.get(key)
  if (hit) return hit
  const dir = mkdtempSync(join(tmpdir(), 'nui-web-'))
  try {
    const entry = join(dir, 'app.tsx')
    writeFileSync(entry, source)
    const outfile = join(dir, 'native.js')
    build(entry, outfile, ns)
    const out = readFileSync(outfile, 'utf8')
    cache.set(key, out)
    return out
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

/** Builds a TSX file of the SDK (a conformance app) into a bundle. */
export async function bundleOfFile(entry: string, ns: string): Promise<string> {
  const dir = mkdtempSync(join(tmpdir(), 'nui-web-'))
  try {
    const outfile = join(dir, 'native.js')
    build(entry, outfile, ns)
    return readFileSync(outfile, 'utf8')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}
