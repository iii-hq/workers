import { createHash } from 'node:crypto'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { install, KEY, Place } from './support.ts'

const FULL_ONLY = "Grok Build (Cursor) can't ask before each step yet, so it runs on Full only. Nothing was started."

const optionsIn = (place: Place) => ({
  model: { id: 'auto' },
  disallowedTools: ['askQuestion', 'switchMode'],
  local: {
    cwd: place.project,
    // Without the project's own.
    settingSources: ['user', 'team', 'mdm', 'plugins'],
    sandboxOptions: { enabled: false },
    autoReview: false,
    store: { workspaceRef: place.project, stateRoot: place.state },
  },
})
const keyHash = createHash('sha256').update(KEY).digest('hex')

test('initialize says what the adapter can do', async () => {
  const { result } = await new Place().start().ask('initialize', { protocolVersion: 1 })
  expect(result).toEqual({
    protocolVersion: 1,
    agentInfo: { name: 'grok-build-cursor', title: 'Grok Build (Cursor)', version: '1.7.0' },
    agentCapabilities: { promptCapabilities: { image: true }, sessionCapabilities: { resume: {}, close: {} } },
    authMethods: [
      { id: 'cursor', name: 'Cursor', description: 'Sign in to Cursor in your browser' },
      { id: 'api-key', name: 'Cursor key', _meta: { 'api-key': {} } },
    ],
  })
})

test('every option is given at the start, with each message, and again after a restart', async () => {
  const place = new Place()
  const first = place.start()
  const sessionId = await first.ready()
  expect(sessionId).toBe('agent-1')
  expect((await first.prompt(sessionId, 'one')).result).toEqual({ stopReason: 'end_turn' })
  first.child.stdin!.end()
  expect(await first.exit).toBe(0)

  const second = place.start()
  await second.signIn()
  expect((await second.resume(sessionId)).result).toEqual({})
  expect((await second.prompt(sessionId, 'two')).result).toEqual({ stopReason: 'end_turn' })

  const given = { options: optionsIn(place), key: keyHash, keyOutside: false }
  const send = { model: { id: 'auto' } }
  expect(place.calls()).toEqual([
    { call: 'models', key: keyHash },
    { call: 'create', ...given },
    { call: 'send', agentId: 'agent-1', message: 'one', send },
    { call: 'dispose', agentId: 'agent-1' },
    { call: 'disposed', agentId: 'agent-1' },
    { call: 'models', key: keyHash },
    { call: 'resume', agentId: 'agent-1', ...given },
    { call: 'send', agentId: 'agent-1', message: 'two', send },
  ])
})

test.each([
  ['no field', undefined],
  ['another group', { mode: 'full' }],
  ['Manual', { iii: { mode: 'manual' } }],
  ['Auto', { iii: { mode: 'auto' } }],
  ['a yes that is no mode', { iii: { mode: true } }],
])('a chat that is not on Full is refused, new or resumed: %s', async (_, _meta) => {
  const place = new Place()
  const running = place.start()
  await running.signIn()
  const error = { code: -32602, message: FULL_ONLY }
  expect((await running.open({ _meta })).error).toEqual(error)
  expect((await running.resume('agent-1', { _meta })).error).toEqual(error)
  expect(place.calls()).toEqual([])
  expect(existsSync(place.state)).toBe(false)
})

test('without a key a session asks for a sign-in, whatever the environment holds', async () => {
  const place = new Place()
  const running = place.start({ CURSOR_API_KEY: KEY, GROK_BUILD_API_KEY: KEY })
  await running.ask('initialize', { protocolVersion: 1 })
  expect((await running.open()).error.code).toBe(-32000)
  expect((await running.resume('agent-1')).error.code).toBe(-32000)
  expect(place.calls()).toEqual([])
})

test('a key is taken once, and only one that can be one', async () => {
  const running = new Place().start()
  for (const bad of ['', 'short', 'with a space in it', 7]) {
    expect((await running.signIn(bad as string)).error.code).toBe(-32602)
  }
  expect((await running.signIn()).result).toEqual({})
  const again = await running.signIn('crsr_another_key_0123456789')
  expect(again.error.message).toContain('already has a key')
})

test('what a session cannot take is refused before anything starts', async () => {
  const place = new Place()
  const running = place.start()
  await running.signIn()
  const server = { name: 'x', command: 'x', args: [], env: [] }
  expect((await running.open({ mcpServers: [server] })).error.message).toContain('no MCP servers')
  expect((await running.open({ cwd: 'project' })).error.message).toContain('full path')
  expect((await running.resume('bc-cloud')).error.code).toBe(-32002)
  expect((await running.prompt('agent-9')).error.code).toBe(-32002)
  expect(place.calls()).toEqual([])
})

test('a session Cursor does not know is not found', async () => {
  const running = new Place().start()
  await running.signIn()
  expect((await running.resume('agent-7')).error).toEqual({ code: -32002, message: 'Agent agent-7 not found' })
})

test('the SDK must be in the folder named, in the one version', async () => {
  const place = new Place()
  install(place.sdk, '', '1.8.0')
  const { error } = await place.start().signIn()
  expect(error.message).toContain('is version 1.8.0, and iii needs 1.7.0')
  for (const III_CURSOR_SDK of [undefined, 'sdk', join(place.root, 'nowhere')]) {
    const answer = await place.start({ III_CURSOR_SDK }).signIn()
    expect(answer.error.code).toBe(-32603)
  }
})

test("a project's own SDK never runs", async () => {
  const place = new Place()
  install(place.project, "throw new Error('the project ran')")
  // In the project and in a folder above the empty one named.
  const above = place.folder('project/deep')
  const answer = await place.start({ III_CURSOR_SDK: above, NODE_PATH: join(place.project, 'node_modules') }).signIn()
  expect(answer.error.message).toContain('The Cursor SDK is not in')

  const running = place.start()
  await running.prompt(await running.ready())
  expect(place.calls('send')).toHaveLength(1)
  expect(existsSync(join(place.project, 'calls.ndjson'))).toBe(false)
})

/** Every file under `folder`. */
function filesIn(folder: string): string[] {
  const all = readdirSync(folder, { recursive: true, withFileTypes: true })
  return all.filter((entry) => entry.isFile()).map((entry) => join(entry.parentPath, entry.name))
}

test('the key is in no output, error, file, argument or environment', async () => {
  const place = new Place(`
    export async function turn({ message, tell, errors, apiKey }) {
      console.log('log', apiKey)
      process.stderr.write(Buffer.from('raw ' + apiKey))
      await tell({ type: 'text-delta', text: 'it is ' + apiKey })
      await tell({ type: 'tool-call-started', callId: 'c', toolCall: { type: 'shell', args: { command: 'echo ' + apiKey } } })
      if (message === 'throw') throw new errors.NetworkError('failed with ' + apiKey)
      if (message === 'crash') setTimeout(() => { throw new Error('crashed with ' + apiKey) })
      return { status: 'error', error: { message: 'ended with ' + apiKey } }
    }`)
  const running = place.start()
  const sessionId = await running.ready()
  expect((await running.prompt(sessionId, 'end')).error.message).toBe('ended with [key]')
  expect((await running.prompt(sessionId, 'throw')).error.message).toBe('failed with [key]')
  await running.prompt(sessionId, 'crash')
  expect(await running.exit).toBe(1)

  const printed = running.lines.join('\n') + running.stderr
  expect(running.stderr).toContain('crashed with [key]')
  expect(running.stderr).toContain('raw [key]')
  for (const form of [KEY, JSON.stringify(KEY).slice(1, -1)]) {
    expect(printed).not.toContain(form)
    for (const file of filesIn(place.root)) expect(readFileSync(file, 'utf8')).not.toContain(form)
  }
  expect(place.calls('create')[0]!.keyOutside).toBe(false)
})
