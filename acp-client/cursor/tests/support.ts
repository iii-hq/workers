import { type ChildProcess, spawn } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { afterEach, expect } from 'vitest'

export const KEY = 'crsr_made_up_"key\\_for_tests_0123456789'
export const FULL = { iii: { mode: 'full' } }
const BUILT = fileURLToPath(new URL('../dist/adapter.mjs', import.meta.url))
const STAND_IN = fileURLToPath(new URL('./stand-in/', import.meta.url))

type Json = Record<string, any>

/** Puts the stand-in where npm would have installed the SDK. */
export function install(folder: string, script: string, version = '1.7.0'): void {
  const sdk = join(folder, 'node_modules', '@cursor', 'sdk')
  mkdirSync(sdk, { recursive: true })
  for (const file of ['index.js', 'sqlite.js']) cpSync(join(STAND_IN, file), join(sdk, file))
  const exports = {
    '.': { bun: './none.js', import: './index.js', require: './none.cjs' },
    './sqlite': { bun: './none.js', import: './sqlite.js' },
  }
  writeFileSync(join(sdk, 'package.json'), JSON.stringify({ name: '@cursor/sdk', type: 'module', version, exports }))
  writeFileSync(join(folder, 'script.mjs'), script)
}

/** One test's folders: a home, a project, the SDK and its state. */
export class Place {
  readonly root = mkdtempSync(join(tmpdir(), 'iii-cursor-'))
  readonly project = this.folder('project')
  readonly sdk = this.folder('sdk')
  readonly state = join(this.root, 'state')

  constructor(script = 'export const turn = () => {}') {
    install(this.sdk, script)
  }

  folder(name: string): string {
    const folder = join(this.root, name)
    mkdirSync(folder, { recursive: true })
    return folder
  }

  /** What the stand-in was asked, in order. */
  calls(name?: string): Json[] {
    const file = join(this.sdk, 'calls.ndjson')
    const lines = existsSync(file) ? readFileSync(file, 'utf8').trim().split('\n') : []
    return lines.map((line) => JSON.parse(line)).filter(({ call }) => name === undefined || call === name)
  }

  start(env: Record<string, string | undefined> = {}): Running {
    const running = new Running(this, env)
    open.push(running)
    return running
  }
}

const open: Running[] = []
afterEach(async () => {
  for (const running of open.splice(0)) {
    running.child.kill('SIGKILL')
    await running.exit
    rmSync(running.place.root, { recursive: true, force: true })
    expect(running.stderr).not.toContain('A CONNECTION WAS OPENED')
  }
})

export class Running {
  readonly child: ChildProcess
  readonly exit: Promise<number | null>
  readonly lines: string[] = []
  stderr = ''
  private id = 0
  private readonly waiting = new Map<number, (answer: Json) => void>()
  private readonly watching = new Set<() => void>()

  constructor(
    readonly place: Place,
    env: Record<string, string | undefined>,
  ) {
    const own = { PATH: process.env.PATH, HOME: place.folder('home'), III_CURSOR_SDK: place.sdk }
    // With the real library there is no network at all: tests/real-library.sh.
    const args = process.env.REAL_CURSOR_SDK ? [BUILT] : ['--import', join(STAND_IN, 'no-network.mjs'), BUILT]
    this.child = spawn(process.execPath, args, {
      cwd: place.project,
      env: { ...own, III_CURSOR_STATE: place.state, ...env },
    })
    this.exit = new Promise((done) => this.child.on('close', done))
    this.child.stderr!.on('data', (chunk) => {
      this.stderr += chunk
      for (const look of this.watching) look()
    })
    createInterface({ input: this.child.stdout! }).on('line', (line) => {
      this.lines.push(line)
      const message = JSON.parse(line)
      // A question of the adapter's own has ids of its own.
      if (message.method === undefined) this.waiting.get(message.id)?.(message)
      for (const look of this.watching) look()
    })
  }

  send(message: Json): void {
    this.child.stdin!.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`)
  }

  /** The whole answer, a result or an error. */
  ask(method: string, params: Json): Promise<Json> {
    const id = ++this.id
    this.send({ id, method, params })
    return new Promise((done) => this.waiting.set(id, done))
  }

  async signIn(key = KEY): Promise<Json> {
    const first = await this.ask('initialize', { protocolVersion: 1, clientCapabilities: {} })
    if (first.error) return first
    return this.ask('authenticate', { methodId: 'api-key', _meta: { 'api-key': { apiKey: key } } })
  }

  open(more: Json = {}): Promise<Json> {
    return this.ask('session/new', { cwd: this.place.project, mcpServers: [], _meta: FULL, ...more })
  }

  resume(sessionId: string, more: Json = {}): Promise<Json> {
    const params = { sessionId, cwd: this.place.project, mcpServers: [], _meta: FULL, ...more }
    return this.ask('session/resume', params)
  }

  /** Signed in, with a session. */
  async ready(): Promise<string> {
    await this.signIn()
    const { result, error } = await this.open()
    expect(error).toBeUndefined()
    return result.sessionId
  }

  prompt(sessionId: string, text = 'hello'): Promise<Json> {
    return this.ask('session/prompt', { sessionId, prompt: [{ type: 'text', text }] })
  }

  /** The updates of the chat so far. */
  updates(): Json[] {
    const messages = this.lines.map((line) => JSON.parse(line))
    return messages.filter(({ method }) => method === 'session/update').map(({ params }) => params.update)
  }

  /** What the adapter asks, and hasn't been answered here. */
  questions(): Json[] {
    const messages = this.lines.map((line) => JSON.parse(line))
    return messages.filter(({ method, id }) => method !== undefined && id !== undefined)
  }

  /** Resolves once `seen` holds after some output. */
  until(seen: () => boolean): Promise<void> {
    return new Promise((done) => {
      const look = () => {
        if (!seen()) return
        this.watching.delete(look)
        done()
      }
      this.watching.add(look)
      look()
    })
  }
}
