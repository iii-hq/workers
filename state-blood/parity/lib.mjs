// Starts a private engine and the two workers for the tests. Nothing here touches port 49134 or
// real data: every port is free and every directory is temporary.
import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { connect, createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { registerWorker } from 'iii-sdk'
import { WebSocketServer } from 'ws'

const here = dirname(fileURLToPath(import.meta.url))
// Absolute, because each process runs in a directory of its own. A plain name comes from PATH.
const III = process.env.III_BIN ?? 'iii'
const ENGINE = III.includes('/') ? resolve(III) : III
const BLOOD = resolve(process.env.STATE_BLOOD_BIN ?? join(here, '../dist/state-blood'))
const RUST = resolve(process.env.STATE_RUST_BIN ?? join(here, '../../state/target/release/state'))

// Whatever a test leaves behind goes away with the test process.
const live = new Set()
const dirs = []
process.on('exit', () => {
  for (const proc of live) proc.kill('SIGKILL')
  for (const dir of dirs) rmSync(dir, { recursive: true, force: true })
})

export const sleep = (ms) => new Promise((done) => setTimeout(done, ms))

export function tempDir() {
  const dir = mkdtempSync(join(tmpdir(), 'state-blood-'))
  dirs.push(dir)
  return dir
}

// Every SDK announces its process under HOME, also the one that the tests use as a client. Not the real one.
process.env.HOME = tempDir()
delete process.env.USERPROFILE

/** Retries fn until it returns something other than undefined or false. */
export async function waitFor(fn, ms) {
  const end = Date.now() + ms
  let last
  for (;;) {
    try {
      const got = await fn()
      if (got !== undefined && got !== false) return got
    } catch (error) {
      last = error
    }
    if (Date.now() > end) throw new Error('timed out after ' + ms + ' ms', { cause: last })
    await sleep(50)
  }
}

// What the workers read from the environment. Only a test may give these.
const VARIABLES = ['NAMESPACE', 'WORKER_NAME', 'TOKEN', 'ISOLATION', 'CONFIG_NAME', 'COMPOSE_DIR', 'STATE_UI_WATCH'].map((name) => 'III_' + name)

/** The environment of a process: ours, without what a worker reads, and then the variables of the test. */
export function childEnv(variables = {}) {
  const env = { ...process.env, NO_COLOR: '1', III_URL: 'ws://127.0.0.1:1' }
  for (const name of VARIABLES) delete env[name]
  Object.assign(env, variables)
  // Also when the test gives no address: an empty one, or none, is the port of a real engine too.
  if (!env.III_URL || env.III_URL === 'undefined') env.III_URL = 'ws://127.0.0.1:1'
  return env
}

function start(command, args, variables) {
  // A directory of its own, so that nothing writes data/ in the checkout.
  const proc = spawn(command, args, { cwd: tempDir(), env: childEnv(variables), stdio: ['ignore', 'pipe', 'pipe'] })
  live.add(proc)
  const out = { proc, logs: '' }
  for (const stream of [proc.stdout, proc.stderr]) stream.on('data', (chunk) => (out.logs += chunk))
  out.exited = new Promise((done) => {
    proc.on('error', (error) => {
      live.delete(proc)
      out.logs += String(error)
      done({ code: null, signal: null })
    })
    proc.on('exit', (code, signal) => {
      live.delete(proc)
      done({ code, signal })
    })
  })
  out.stop = (signal = 'SIGTERM') => {
    proc.kill(signal)
    return out.exited
  }
  return out
}

function anyPort() {
  return new Promise((done) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const { port } = server.address()
      server.close(() => done(port))
    })
  })
}

/** A free port, but never the one of a real engine. */
export async function freePort(pick = anyPort) {
  let port
  do port = await pick()
  while (port === 49134)
  return port
}

function portOpen(port) {
  return new Promise((done) => {
    const socket = connect(port, '127.0.0.1')
    socket.on('connect', () => (socket.destroy(), done(true)))
    socket.on('error', () => done(false))
  })
}

export async function startEngine({ command = ENGINE, ms = 20000 } = {}) {
  const port = await freePort()
  const dir = tempDir()
  const config = join(dir, 'engine.yaml')
  mkdirSync(join(dir, 'configuration'))
  writeFileSync(
    config,
    [
      'workers:',
      '  - name: configuration',
      '    config:',
      '      adapter: { name: fs, config: { directory: ' + JSON.stringify(join(dir, 'configuration')) + ' } }',
      '      ttl_seconds: 0',
      '  - name: iii-worker-manager',
      '    config: { port: ' + port + ' }',
      '',
    ].join('\n'),
  )
  const engine = { url: 'ws://127.0.0.1:' + port, configuration: join(dir, 'configuration') }
  const boot = async () => {
    const run = start(command, ['--no-update-check', '-c', config])
    engine.stop = run.stop
    await waitFor(() => portOpen(port), ms).catch(async (cause) => {
      // A process that stays keeps the test run open.
      await run.stop('SIGKILL')
      throw new Error('engine did not start:\n' + run.logs, { cause })
    })
  }
  engine.restart = async () => {
    await engine.stop('SIGKILL')
    await boot()
  }
  await boot()
  return engine
}

/** A TCP relay to the engine whose connections the test can cut. The engine's first answer waits holdMs.
 * After silence() it cuts them, takes new ones and never answers. sent() is the number of bytes from the
 * worker, and cutAfter(bytes) cuts when that many more have come. */
export async function startRelay(engineUrl, holdMs = 0) {
  const target = Number(new URL(engineUrl).port)
  const pairs = new Set()
  let silent = false
  let sent = 0
  let cutAt = Infinity
  const count = (chunk) => {
    sent += chunk.length
    if (sent < cutAt) return
    cutAt = Infinity
    cut()
  }
  const server = createServer((near) => {
    const pair = [near, connect(target, '127.0.0.1')]
    pairs.add(pair)
    pair.forEach((socket, i) => {
      if (!silent) setTimeout(() => (socket.pipe(pair[1 - i]), i || socket.on('data', count)), i * holdMs)
      socket.on('error', () => {})
      socket.on('close', () => (pair[1 - i].destroy(), pairs.delete(pair)))
    })
  })
  const port = await freePort()
  await new Promise((done) => server.listen(port, '127.0.0.1', done))
  const cut = () => pairs.forEach((pair) => pair.forEach((socket) => socket.destroy()))
  const silence = () => ((silent = true), cut())
  const cutAfter = (bytes) => (cutAt = sent + bytes)
  const close = () => (cut(), server.close())
  return { url: 'ws://127.0.0.1:' + server.address().port, cut, cutAfter, silence, sent: () => sent, close }
}

/** An engine that the test plays. link(n) resolves to the connection n when the worker observes its configuration on it,
 * which it does after it has announced itself and registered its functions. After failNext() it reads nothing from the
 * next connection and ends it, and does not count it. stored is the value of the configuration entry. answers changes
 * what a function of the engine does: it takes the data and returns the result, or throws { code, message }; without a
 * result nobody gets an answer. calls lists what the worker called, with its numbers as in exact(). */
export async function startFakeEngine({ stored = null, answers = {} } = {}) {
  // A worker that lost its own engine looks for it on port 49134 and must not find this one.
  const server = new WebSocketServer({ host: '127.0.0.1', port: await freePort() })
  await new Promise((done) => server.on('listening', done))
  const functions = {
    'configuration::ensure': ({ initial_value }) => ((stored ??= initial_value), {}),
    'configuration::get': ({ id }) => ({ id, value: stored }),
    'configuration::set': ({ value }) => ((stored = value), {}),
    'engine::workers::list': () => ({ workers: [] }),
    ...answers,
  }
  const answer = (id, data) => {
    if (!functions[id]) return { error: { code: 'function_not_found', message: id } }
    try {
      return { result: functions[id](data) }
    } catch (error) {
      return { error }
    }
  }
  const calls = []
  const links = []
  let fail = false
  server.on('connection', (ws, { headers }) => {
    if (fail) {
      fail = false
      ws.pause()
      setTimeout(() => ws.terminate(), 500)
      return
    }
    const n = links.length
    const link = { ws, headers, messages: [], send: (message) => ws.send(JSON.stringify(message)) }
    link.replies = () => link.messages.filter(({ type }) => type === 'invocationresult')
    ws.on('message', (text) => {
      const message = JSON.parse(text)
      const { type, invocation_id, function_id, data } = message
      link.messages.push(message)
      if (type !== 'invokefunction' || !invocation_id) return
      const { namespace, data: sent } = exact(text)
      calls.push({ function_id, namespace, data: sent })
      const reply = answer(function_id, data)
      if (reply.result || reply.error) link.send({ type: 'invocationresult', invocation_id, function_id, ...reply })
    })
    ws.on('error', () => {})
    links.push(link)
    link.send({ type: 'workerregistered', worker_id: 'w' + n, reattach_token: 't' + n, features: ['observe.v1', 'observe.v2'] })
  })
  const serves = (link) => link?.messages.some(({ type, source }) => type === 'observe' && source.function_id === 'configuration::on-updated')
  return {
    url: 'ws://127.0.0.1:' + server.address().port,
    calls,
    link: (n) => waitFor(() => serves(links[n]) && links[n], 10000),
    failNext: () => (fail = true),
    close: () => (links.forEach(({ ws }) => ws.terminate()), server.close()),
  }
}

/** The settings of a worker that keeps its files in this folder. */
export const kv = (dataDir, saveMs = 200) => ({
  adapter: { name: 'kv', config: { store_method: 'file_based', file_path: dataDir, save_interval_ms: saveMs } },
})

/** The options for these settings. JSON is YAML too. */
function seedArgs(seed) {
  const config = join(tempDir(), 'state.yaml')
  writeFileSync(config, JSON.stringify(seed))
  return ['--config', config]
}

/** The engine stores the settings only the first time that it sees configName. env gives more variables. */
export function startBlood({ url, dataDir, namespace = 'blood', saveMs, configName = 'state-blood', seed = kv(dataDir, saveMs), env }) {
  return start(BLOOD, ['--url', url, ...seedArgs(seed)], { III_NAMESPACE: namespace, III_CONFIG_NAME: configName, ...env })
}

export function startRust({ url, dataDir, saveMs, configName = 'state', seed = kv(dataDir, saveMs), env }) {
  return start(RUST, ['--url', url, ...seedArgs(seed)], { OTEL_ENABLED: 'false', III_CONFIG_NAME: configName, ...env })
}

/** Each worker with just these options and variables. */
export const BOTH = [
  (args, env) => start(RUST, args, { OTEL_ENABLED: 'false', ...env }),
  (args, env) => start(BLOOD, args, env),
]

/** call() rejects with the engine's error: { code, message }. observe() runs seen for each event that the filters let through.
 * iii is the SDK, for what these do not do. */
export function client(url, workerName = 'state-blood-tests') {
  // Without one the SDK takes III_URL, and then the port of a real engine.
  if (!url) throw new Error('a client needs an address')
  const iii = registerWorker(url, { workerName, invocationTimeoutMs: 15000, otel: { enabled: false } })
  let observers = 0
  return {
    call: (functionId, payload, namespace) => iii.trigger({ function_id: functionId, payload, namespace }),
    observe: (functionId, namespace, seen, filters) => {
      const target = 'tests::seen-' + ++observers
      iii.registerFunction(target, async (event) => (seen(event), null))
      return iii.observe({ function_id: functionId, namespace, filters }, target)
    },
    close: () => iii.shutdown(),
    iii,
  }
}

/** A number as this exact JSON text, such as 1.0 or an integer beyond 2^53. */
export const num = (text) => JSON.rawJSON(text)

/** Parses JSON and keeps what JS numbers lose: 1 is not 1.0, and large integers stay exact. */
export const exact = (text) =>
  JSON.parse(text, (_, value, context) => {
    if (typeof value !== 'number') return value
    return /[.eE]/.test(context.source) ? 'float ' + Number(context.source) : 'int ' + context.source
  })

/** A client below the SDK, so that replies can be compared with exact(). */
export async function exactClient(url) {
  const ws = new WebSocket(url)
  await new Promise((done, failed) => ((ws.onopen = done), (ws.onerror = failed)))
  const waiting = new Map()
  ws.onmessage = ({ data }) => {
    const message = JSON.parse(data)
    const done = waiting.get(message.invocation_id)
    if (message.type !== 'invocationresult' || !done) return
    waiting.delete(message.invocation_id)
    done(message.error ? { error: message.error.code } : { result: exact(data).result })
  }
  let last = 0
  const call = (functionId, payload, namespace) =>
    new Promise((done, failed) => {
      const invocation_id = '00000000-0000-4000-8000-' + String(++last).padStart(12, '0')
      const timer = setTimeout(() => failed(new Error('no reply to ' + functionId + ' in ' + namespace)), 5000)
      waiting.set(invocation_id, (reply) => (clearTimeout(timer), done(reply)))
      ws.send(JSON.stringify({ type: 'invokefunction', invocation_id, function_id: functionId, data: payload, namespace }))
    })
  return { call, close: () => ws.close() }
}

/** Resolves when the worker in this namespace answers. */
export const ready = (c, namespace, ms = 10000) =>
  waitFor(async () => (await c.call('state::list_groups', {}, namespace)).groups !== undefined, ms)
