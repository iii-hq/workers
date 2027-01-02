/* Adding and starting the IDE as a click on a file does it, with a real engine
   and a real Compose. Needs III_BIN and III_IDE_BIN; CI has them and says so
   with III_E2E_REQUIRE. */
import { type ChildProcess, execFile, spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { promisify } from 'node:util'
import { registerWorker } from 'iii-browser-sdk'
import {
  afterAll,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest'
import { bringIde, readIdeState } from './ide-setup'
import {
  __resetIiiClientForTests,
  __setIiiClientDepsForTests,
  disposeIiiClient,
  getIiiClient,
} from './iii-client'

// The worker's page needs the console around it. Everything before that is
// real: what is there, adding, starting, and that the worker answers.
vi.mock('@/lib/ui-slots', () => ({
  getExtPage: () => undefined,
  whenExtPage: async () => true,
}))

const { III_BIN = '', III_IDE_BIN = '', III_E2E_REQUIRE } = process.env

it.runIf(III_E2E_REQUIRE)('has the programs it needs', () => {
  expect([III_BIN, III_IDE_BIN].filter(Boolean)).toHaveLength(2)
})

const freePort = () =>
  new Promise<number>((resolve) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const address = server.address()
      const port = typeof address === 'object' ? (address?.port ?? 0) : 0
      server.close(() => resolve(port))
    })
  })

describe.runIf(III_BIN && III_IDE_BIN)('the IDE, with a real Compose', () => {
  const started: ChildProcess[] = []
  let home = ''
  let called: string[] = []
  const call = async (
    id: string,
    payload: Record<string, unknown> = {},
    // biome-ignore lint/suspicious/noExplicitAny: whatever the engine answers
  ): Promise<any> => (await getIiiClient()).call(id, payload)
  const times = (id: string) => called.filter((one) => one === id).length
  /** The worker itself answers, not only Compose about it. */
  const answers = () =>
    call('coder::read-file', {
      paths: [{ path: path.join(home, 'config.yaml'), stat: true }],
    })

  beforeAll(async () => {
    home = mkdtempSync(path.join(tmpdir(), 'ide-setup-'))
    const at = (file: string) => path.join(home, file)
    const port = await freePort()
    const url = `ws://127.0.0.1:${port}`
    // Nothing here may reach an engine or a home folder that is not this test's.
    const inherited = Object.entries(process.env).filter(
      ([name]) => !/^(?:III|XDG)_/.test(name),
    )
    const env = {
      ...Object.fromEntries(inherited),
      HOME: home,
      III_URL: url,
      III_TELEMETRY_ENABLED: 'false',
      III_ENGINE_WS_URL: url,
    }
    // Each with a group of its own, so what it started can end with it.
    const start = (...args: string[]) => {
      const options = {
        cwd: home,
        env,
        stdio: 'ignore',
        detached: true,
      } as const
      const child = spawn(III_BIN, args, options)
      started.push(child)
      return child
    }
    const run = `exec ${JSON.stringify(III_IDE_BIN)} --url ${url}`
    writeFileSync(
      at('config.yaml'),
      `workers:\n  - name: iii-worker-manager\n    config: { host: 127.0.0.1, port: ${port} }\n`,
    )
    // Without its engine named, a project can't give up its last worker.
    writeFileSync(
      at('worker-compose.yaml'),
      `namespace: default\nengine:\n  url: ${url}\ncontainers:\n  ide:\n    worker: path://./ide\n    scripts:\n      run: ${run}\n`,
    )
    // What Compose runs when the worker is added by its folder.
    mkdirSync(at('ide'))
    writeFileSync(
      at('ide/iii.worker.yaml'),
      `iii: v1\nname: ide\nscripts:\n  start: ${run}\n`,
    )
    const engine = start('--no-update-check', '-c', at('config.yaml'))
    await vi.waitFor(
      () =>
        promisify(execFile)(
          III_BIN,
          ['call', '--engine', url, 'engine::workers::list', '--json', '{}'],
          { cwd: home, env, timeout: 10_000 },
        ),
      { timeout: 60_000, interval: 300 },
    )
    // Somebody else's engine could have taken the port: then this one goes.
    await new Promise((resolve) => setTimeout(resolve, 1_000))
    expect([engine.exitCode, engine.signalCode]).toEqual([null, null])
    start('compose', '--engine', url, '--up', '-f', at('worker-compose.yaml'))

    __setIiiClientDepsForTests({
      resolveWsUrl: () => url,
      resolveNamespace: async () => 'default',
      savedEngine: () => undefined,
      registerWorker: (address, options) => {
        const sdk = registerWorker(address, options)
        const send = sdk.call.bind(sdk)
        sdk.call = ((request: { function_id: string; payload: object }) => {
          called.push(request.function_id)
          // The one thing that is not as in the console: the worker that was
          // built here is added, not the one the public registry has today.
          const workers =
            request.function_id === 'compose::add'
              ? { workers: ['path://./ide'] }
              : {}
          return send({
            ...request,
            payload: { ...request.payload, ...workers },
          })
        }) as typeof sdk.call
        return sdk
      },
    })
    await vi.waitFor(answers, { timeout: 60_000, interval: 500 })
    // `down`, `add` and the like are there once the whole project is.
    await vi.waitFor(
      () => call('engine::functions::info', { function_id: 'compose::down' }),
      { timeout: 30_000, interval: 300 },
    )
  }, 160_000)

  beforeEach(() => {
    called = []
  })

  afterAll(async () => {
    await disposeIiiClient().catch(() => {})
    __resetIiiClientForTests()
    for (const child of started.reverse()) {
      if (child.exitCode === null && child.signalCode === null) {
        const gone = new Promise((resolve) => child.once('exit', resolve))
        child.kill()
        // Compose stops its workers first, each in up to 10 seconds.
        const late = setTimeout(() => child.kill('SIGKILL'), 25_000)
        await gone
        clearTimeout(late)
      }
      try {
        // Whatever it left behind.
        if (child.pid) process.kill(-child.pid, 'SIGKILL')
      } catch {
        // Nothing did.
      }
    }
    rmSync(home, { recursive: true, force: true, maxRetries: 5 })
  }, 60_000)

  it('starts the one that was stopped', async () => {
    await call('compose::down', { container: 'ide' })
    await vi.waitFor(async () => expect(await readIdeState()).toBe('stopped'), {
      timeout: 30_000,
      interval: 300,
    })
    await expect(answers()).rejects.toThrow()
    await bringIde('stopped')
    await answers()
    expect(times('compose::add')).toBe(0)
  }, 90_000)

  it('adds the one that is not there', async () => {
    const { operation_id } = await call('compose::remove', { workers: ['ide'] })
    await vi.waitFor(
      async () =>
        expect(
          await call('compose::operation', { operation_id }),
        ).toMatchObject({ status: 'succeeded' }),
      { timeout: 30_000, interval: 300 },
    )
    await vi.waitFor(async () => expect(await readIdeState()).toBe('absent'), {
      timeout: 30_000,
      interval: 300,
    })
    await expect(answers()).rejects.toThrow()
    // Two clicks meanwhile share one setup.
    await Promise.all([bringIde('absent'), bringIde('absent')])
    await answers()
    expect(times('compose::add')).toBe(1)
  }, 180_000)
})
