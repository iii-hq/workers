/** An engine and a session manager of their own, in a home of their own, with the worker between them. */
import { type ChildProcess, spawn } from 'node:child_process'
import { createWriteStream, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { connect, createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { after, before } from 'node:test'
import { fileURLToPath } from 'node:url'
import { type IIIClient, registerWorker } from 'iii-sdk'

export const MINUTE = 60_000
export const HOUR = 60 * MINUTE
export const YEAR = new Date().getUTCFullYear()

const binary = (name: string) => {
  const path = process.env[name]
  if (!path) throw new Error(`${name} must name a binary`)
  return path
}

const freePort = () =>
  new Promise<number>((resolve, reject) => {
    const server = createServer().once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      server.close(() =>
        address && typeof address === 'object' ? resolve(address.port) : reject(new Error('no port')),
      )
    })
  })

export const until = async <T>(what: string, look: () => Promise<T | undefined>): Promise<T> => {
  const end = Date.now() + 60_000
  let last: unknown
  while (Date.now() < end) {
    try {
      const found = await look()
      if (found !== undefined) return found
    } catch (error) {
      last = error
    }
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  throw new Error(`waited a minute for ${what}: ${last}`)
}

const home = mkdtempSync(join(tmpdir(), 'wrapped-e2e-'))
/** A folder for each test file, or the next one would write over the logs of the one that failed. */
const logs = join(process.env.WRAPPED_E2E_LOGS ?? home, 'logs', basename(process.argv[1] ?? '', '.e2e.ts'))
const children: ChildProcess[] = []
const run = (name: string, command: string, args: string[], env: NodeJS.ProcessEnv = {}) => {
  const child = spawn(command, args, {
    cwd: home,
    // Nothing of the person who runs this: a home of its own, and no engine but the one started here.
    env: { PATH: process.env.PATH, HOME: home, III_TELEMETRY_ENABLED: 'false', ...env },
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  const log = createWriteStream(join(logs, `${name}.log`))
  child.stdout.pipe(log)
  child.stderr.pipe(log)
  children.push(child)
  return child
}

/** Gone when this returns, asked politely first. */
const stop = (child: ChildProcess) =>
  new Promise<void>((resolve) => {
    if (child.exitCode !== null || child.signalCode !== null) return resolve()
    const force = setTimeout(() => child.kill('SIGKILL'), 3_000)
    child.once('exit', () => {
      clearTimeout(force)
      resolve()
    })
    child.kill()
  })

let iii: IIIClient
export const call = <T>(function_id: string, payload: Record<string, unknown>, timeoutMs = 20_000) =>
  iii.call({ function_id, payload, timeoutMs }) as Promise<T>

/** The worker's process, once the stack is up. */
export let worker: ChildProcess

before(async () => {
  mkdirSync(logs, { recursive: true })
  const port = await freePort()
  const url = `ws://127.0.0.1:${port}`
  const config = join(home, 'config.yaml')
  writeFileSync(
    config,
    `workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: ${port}\n`,
  )
  run('engine', binary('III_BIN'), ['--no-update-check', '-c', config])
  await until(
    'the engine',
    () =>
      new Promise<true>((resolve, reject) => {
        const socket = connect(port, '127.0.0.1', () => {
          socket.destroy()
          resolve(true)
        }).once('error', reject)
      }),
  )
  run('session-manager', binary('SESSION_MANAGER_BIN'), ['--url', url])
  worker = run('wrapped', process.execPath, [fileURLToPath(new URL('../../src/index.ts', import.meta.url))], {
    III_URL: url,
  })
  // The SDK leaves a mark in the home folder while it is connected.
  process.env.HOME = home
  iii = registerWorker(url, { workerName: 'wrapped-e2e' })
  await until('the session manager', () => call('session::list', { limit: 1 }))
})

after(async () => {
  await iii?.shutdown()
  await Promise.all(children.map(stop))
  rmSync(home, { recursive: true, force: true, maxRetries: 5 })
})
