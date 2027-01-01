/**
 * A stand-in for `@cursor/sdk`, made from its public documentation. What it
 * does in a turn is up to `script.mjs` beside its `node_modules`; every call it
 * gets is a line in `calls.ndjson` there, with the key as a hash.
 */
import { createHash } from 'node:crypto'
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const script = await import(new URL('../../../script.mjs', import.meta.url).href)

/** A picture's data is long, so its length stands for it. */
const short = (name, value) => (name === 'data' ? value.length : value)
const record = (call, details) =>
  appendFileSync(join(root, 'calls.ndjson'), `${JSON.stringify({ call, ...details }, short)}\n`)

export class CursorSdkError extends Error {
  constructor(message, options = {}) {
    super(message)
    Object.assign(this, options)
    this.name = new.target.name
  }
}
export class AuthenticationError extends CursorSdkError {}
export class RateLimitError extends CursorSdkError {}
export class NetworkError extends CursorSdkError {}
export class AgentNotFoundError extends CursorSdkError {}
export class AgentBusyError extends CursorSdkError {}
const errors = { AuthenticationError, RateLimitError, NetworkError }

const hashOf = (key) => createHash('sha256').update(key).digest('hex')

/** The options as they came, the key and the store in a form that can be compared. */
function shown({ apiKey, local: { store, ...local }, ...options }) {
  const everywhere = [...Object.values(process.env), ...process.argv, ...process.execArgv]
  return {
    options: { ...options, local: { ...local, store: store.at } },
    key: hashOf(apiKey),
    keyOutside: everywhere.some((text) => text.includes(apiKey)),
  }
}

const listOf = (store) => join(store.at.stateRoot, 'agents.json')
function known(store) {
  try {
    return JSON.parse(readFileSync(listOf(store), 'utf8'))
  } catch {
    return []
  }
}

function handle(agentId, options) {
  let active
  return {
    agentId,
    async send(message, { onDelta, ...send }) {
      record('send', { agentId, message, send })
      if (active && !send.local?.force) throw new AgentBusyError('Agent is busy')
      const stop = new AbortController()
      const tell = (update) => onDelta({ update })
      const { apiKey } = options
      const work = Promise.resolve(script.turn({ message, tell, stop: stop.signal, errors, apiKey, agentId }))
      active = work
      const over = () => {
        if (active === work) active = undefined
      }
      work.then(over, over)
      return {
        wait: () => work.then((result) => result ?? { status: stop.signal.aborted ? 'cancelled' : 'finished' }),
        async cancel() {
          record('cancel', { agentId })
          stop.abort()
        },
      }
    },
    async [Symbol.asyncDispose]() {
      record('dispose', { agentId })
      await script.dispose?.()
      record('disposed', { agentId })
    },
  }
}

export const Agent = {
  async create(options) {
    record('create', shown(options))
    await script.create?.({ options, errors })
    const { store } = options.local
    const agentId = `agent-${known(store).length + 1}`
    writeFileSync(listOf(store), JSON.stringify([...known(store), agentId]))
    return handle(agentId, options)
  },
  async resume(agentId, options) {
    record('resume', { agentId, ...shown(options) })
    if (!known(options.local.store).includes(agentId)) throw new AgentNotFoundError(`Agent ${agentId} not found`)
    return handle(agentId, options)
  },
}

export const Cursor = {
  auth: {
    async login({ onLoginUrl, signal, ...options }) {
      record('login', { options })
      onLoginUrl('https://cursor.example/login?one=time')
      const stopped = new Promise((_, no) => {
        const stop = () => {
          record('login stopped')
          no(new AuthenticationError('Login was cancelled'))
        }
        if (signal.aborted) stop()
        signal.addEventListener('abort', stop)
      })
      return Promise.race([script.login({ errors }), stopped])
    },
  },
  models: {
    async list({ apiKey }) {
      record('models', { key: hashOf(apiKey) })
      return (await script.models?.({ errors, apiKey })) ?? []
    },
  },
}
