/* Adding and starting the `document` worker as the pane does it, against a real
   engine and a real Compose. Needs III_BIN, III_IDE_BIN and III_DOCUMENT_BIN;
   CI has them and says so with III_E2E_REQUIRE. */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import type { Host } from '@iii-dev/console-ui'
import { type ISdk, registerWorker } from 'iii-browser-sdk'
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { readDocument } from '../src/page/document/read'
import { bringWorker, readWorkerState } from '../src/page/document/worker'
import { type Engine, startEngine } from './engine'

const { III_BIN, III_IDE_BIN, III_DOCUMENT_BIN, III_E2E_REQUIRE } = process.env
const FIXTURE = path.resolve(import.meta.dirname, '../../../document/tests/fixtures/sample.odt')

/** What the console gives a page, over a client of its own. */
function consoleHost(sdk: ISdk) {
  const called: string[] = []
  const iii = {
    browserId: 'e2e',
    call: (function_id: string, payload: Record<string, unknown> = {}, { timeoutMs }: { timeoutMs?: number } = {}) => {
      called.push(function_id)
      // The one thing that is not as in the pane: the worker that was built here
      // is added, not the one the public registry has today.
      const workers = function_id === 'compose::add' ? { workers: ['path://./document'] } : {}
      return sdk.call({ function_id, payload: { ...payload, ...workers }, timeoutMs })
    },
    on: (id: string, handler: (event: unknown) => void) => {
      const fn = sdk.registerFunction(`${id}::e2e`, async ({ output }: { output: unknown }) => handler(output))
      return () => fn.unregister()
    },
    observe: (source: { function_id: string }, target: string) => {
      const observer = sdk.observe({ ...source, capture: ['output'] }, target)
      return () => void observer.dispose()
    },
    // The page looks again when it is connected. Without that, only the events
    // tell it that something changed, and they are what is tried here.
    addConnectionStateListener: () => () => {},
  }
  return { host: { iii } as unknown as Host, called }
}

// The one thing the pane takes from a browser here. A whole jsdom would bring a
// WebSocket that doesn't fit Node's.
vi.stubGlobal(
  'FileReader',
  class {
    result = ''
    onload = () => {}
    async readAsDataURL(blob: Blob) {
      this.result = `data:;base64,${Buffer.from(await blob.arrayBuffer()).toString('base64')}`
      this.onload()
    }
  },
)

it.runIf(III_E2E_REQUIRE)('has the programs it needs', () => {
  expect([III_BIN, III_IDE_BIN, III_DOCUMENT_BIN].filter(Boolean)).toHaveLength(3)
})

describe.runIf(III_BIN && III_IDE_BIN && III_DOCUMENT_BIN)('the missing document worker, with a real Compose', () => {
  let engine: Engine
  let sdk: ISdk
  let page: ReturnType<typeof consoleHost>
  const read = () => readDocument(page.host, new Blob([readFileSync(FIXTURE)]), 'sample.odt')
  const times = (id: string) => page.called.filter((called) => called === id).length

  beforeAll(async () => {
    engine = await startEngine(III_BIN ?? '')
    const worker = (name: string, program = '') => {
      mkdirSync(path.join(engine.folder, name))
      // What Compose runs when the worker is added by its folder.
      writeFileSync(path.join(engine.folder, name, 'iii.worker.yaml'), `iii: v1\nname: ${name}\nscripts:\n  start: exec ${JSON.stringify(program)} --url ${engine.url}\n`)
      return `  ${name}:\n    worker: path://./${name}\n    scripts:\n      run: exec ${JSON.stringify(program)} --url ${engine.url}\n`
    }
    const file = path.join(engine.folder, 'worker-compose.yaml')
    writeFileSync(file, `namespace: default\ncontainers:\n${worker('ide', III_IDE_BIN)}${worker('document', III_DOCUMENT_BIN)}`)
    engine.start(III_BIN ?? '', ['compose', '--engine', engine.url, '--up', '-f', file])
    // `down`, `add` and the like are there once the whole project is.
    await vi.waitFor(
      async () => {
        const { projects } = await engine.call('compose::list', {})
        expect(projects[0].containers.map(({ state }: { state: string }) => state)).toEqual(['ready', 'ready'])
        await engine.call('engine::functions::info', { function_id: 'compose::down' })
      },
      { timeout: 90_000, interval: 500 },
    )
    sdk = registerWorker(engine.url)
  }, 100_000)

  beforeEach(() => {
    page = consoleHost(sdk)
  })

  afterAll(async () => {
    await sdk?.shutdown().catch(() => {})
    await engine?.stop()
  }, 60_000)

  it('starts the one that is stopped, and reads the file', async () => {
    await engine.call('compose::down', { container: 'document' })
    await expect(read()).rejects.toMatchObject({ problem: 'missing' })
    const state = await readWorkerState(page.host)
    expect(state).toMatchObject({ is: 'stopped' })
    if (state) await bringWorker(page.host, state)
    expect((await read()).body).toContain('# Orchard plan')
  }, 60_000)

  it('adds the one that is not there, and reads the file', async () => {
    await engine.call('compose::remove', { workers: ['document'] })
    await vi.waitFor(async () => expect(await readWorkerState(page.host)).toMatchObject({ is: 'absent' }), { timeout: 30_000, interval: 500 })
    page.called.length = 0
    const state = await readWorkerState(page.host)
    if (state) await bringWorker(page.host, state)
    expect((await read()).body).toContain('# Orchard plan')
    // Without the events it would still wait: a look at the start, and one for
    // the end of the operation.
    expect(times('compose::add')).toBe(1)
    expect(times('compose::operation')).toBeLessThanOrEqual(4)
  }, 180_000)
})
