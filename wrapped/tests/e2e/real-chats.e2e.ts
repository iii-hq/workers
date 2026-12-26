/**
 * The worker against a real engine and a real session manager: how chats are
 * listed and paged, what `content: "usage"` leaves out, and how entries are
 * named is theirs, and no stand-in can vouch for it.
 */
import assert from 'node:assert/strict'
import { type ChildProcess, spawn } from 'node:child_process'
import { createWriteStream, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { connect, createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { type IIIClient, registerWorker } from 'iii-sdk'
import type { Response } from '../../src/report/types.ts'

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const YEAR = new Date().getUTCFullYear()
/** Twelve days in the half of the year that isn't now, so that what happens now is on none of them. */
const START = Date.UTC(YEAR, new Date().getUTCMonth() < 6 ? 7 : 1, 12, 9)
const SECRET = 'a sentence that must stay where it is'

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

const until = async <T>(what: string, look: () => Promise<T | undefined>): Promise<T> => {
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
const logs = process.env.WRAPPED_E2E_LOGS ?? join(home, 'logs')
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
const call = <T>(function_id: string, payload: Record<string, unknown>) =>
  iii.call({ function_id, payload, timeoutMs: 20_000 }) as Promise<T>

const create = async (title: string, rest: Record<string, unknown> = {}) =>
  (await call<{ session_id: string }>('session::create', { title, ...rest })).session_id
const say = (session_id: string, key: string | undefined, timestamp: number) =>
  call<{ entry_id: string }>('session::append', {
    session_id,
    ...(key ? { entry_id: `e_idem_${key}` } : {}),
    message: { role: 'user', timestamp, content: [{ type: 'text', text: SECRET }] },
  })
const answer = (timestamp: number, model: string, cost_usd: number) => ({
  role: 'assistant',
  stop_reason: 'end',
  provider: model.startsWith('gpt') ? 'openai-codex' : 'anthropic',
  model,
  timestamp,
  usage: { input: 1, output: 1, cost_usd },
  content: [{ type: 'text', text: SECRET }],
})
const reply = (session_id: string, timestamp: number, model: string, cost_usd: number) =>
  call<{ entry_id: string }>('session::append', { session_id, message: answer(timestamp, model, cost_usd) })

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
  run('wrapped', process.execPath, [fileURLToPath(new URL('../../src/index.ts', import.meta.url))], { III_URL: url })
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

test('counts a year of real chats', async () => {
  const before = await until('the worker', () => call<Response>('wrapped::report', { year: YEAR }))
  assert.equal(before.report.prompts, 0)

  // 24 chats of a person, one prompt each, on 12 days.
  for (let n = 0; n < 24; n += 1) {
    const at = START + Math.floor(n / 2) * 24 * HOUR + (n % 2) * 20 * MINUTE
    const id = await create(`Chat ${n}`)
    await say(id, `msg-e2e-${n}`, at)
    await reply(id, at + 30 * MINUTE, n < 16 ? 'claude-opus-5-6' : 'gpt-6-astra', 1)
  }
  // One chat longer than a page of messages, with a model nobody knows.
  const long = await create('The long one')
  await say(long, 'msg-e2e-long', START + HOUR)
  const messages = Array.from({ length: 600 }, (_, n) => answer(START + HOUR + n * 1_000, 'a-secret-model', 0.01))
  for (let n = 0; n < messages.length; n += 200)
    await call('session::append-many', { session_id: long, messages: messages.slice(n, n + 200) })
  // What another worker sent, what a sub-agent was told, and an automation are no prompts.
  await say(long, 'canvas-e2e', START + 2 * HOUR)
  await say(long, undefined, START + 2 * HOUR + 1)
  const child = await create('A sub-agent', { metadata: { parent_session_id: long } })
  await say(child, undefined, START + HOUR)
  await reply(child, START + HOUR + 9 * MINUTE, 'gpt-6-astra', 1)
  const automation = await create('Every morning', { kind: 'automation' })
  await say(automation, 'msg-e2e-automation', START)
  await reply(automation, START + 1, 'gpt-6-astra', 100)
  // A fork carries what was said before it, and only what comes after is new.
  const source = await create('Before the fork')
  await say(source, 'msg-e2e-source', Date.now() - 2_000)
  const { entry_id } = await reply(source, Date.now() - 1_000, 'gpt-6-astra', 1)
  const fork = await call<{ session_id: string }>('session::fork', { session_id: source, entry_id, title: 'The fork' })
  await say(fork.session_id, 'msg-e2e-fork', Date.now())
  await reply(fork.session_id, Date.now(), 'gpt-6-astra', 1)
  await call('session::archive', { session_id: source })

  const answered = await call<Response>('wrapped::report', { year: YEAR, time_zone: 'UTC' })
  const { report, titles, unread_chats } = answered
  assert.equal(unread_chats, 0)
  assert.equal(report.prompts, 27)
  assert.equal(report.settledThreads, 1)
  assert.equal(report.daily.find(({ day }) => day === new Date(START).toISOString().slice(0, 10))?.prompts, 3)
  // 24 chats, 600 answers of a cent, the sub-agent, the source and the fork.
  assert.ok(Math.abs((report.spend?.totalUsd ?? 0) - 33) < 0.001, `${report.spend?.totalUsd}`)
  assert.deepEqual(
    report.spend?.models.map(({ model, usd }) => [model.name, usd]),
    [
      ['Opus 5.6', 16],
      ['GPT-6 Astra', 11],
    ],
  )
  assert.ok(Math.abs((report.spend?.restUsd ?? 0) - 6) < 0.001)
  const text = JSON.stringify(answered)
  assert.ok(!text.includes(SECRET))
  assert.ok(!text.includes('a-secret-model'))
  assert.deepEqual(Object.keys(titles), [])
})

test('refuses a time zone nobody knows', async () => {
  await assert.rejects(call('wrapped::report', { time_zone: 'Europe/Zurch' }), /IANA/)
})

test('refuses a field it does not know', async () => {
  await assert.rejects(call('wrapped::report', { timezone: 'Europe/Zurich' }), /timezone/)
})
