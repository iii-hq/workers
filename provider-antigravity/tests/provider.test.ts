import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { hostname, tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import type { IIIClient } from 'iii-sdk'
import { createAntigravity, INSTALL_COMMAND } from '../src/antigravity.ts'
import { AntigravityProvider, renderPrompt, signedIn } from '../src/provider.ts'

const FAKE_AGY = join(dirname(fileURLToPath(import.meta.url)), 'fixtures', 'fake-agy.mjs')
const FAKE_AGY_SIGNED_OUT = join(dirname(fileURLToPath(import.meta.url)), 'fixtures', 'fake-agy-signed-out.mjs')
type Frame = Record<string, any>
type Handler = (payload: unknown) => Promise<any>

class MockIII {
  readonly functions = new Map<string, Handler>()
  readonly observed: Array<{ source: unknown; target: string }> = []
  readonly state = new Map<string, unknown>()
  readonly registrations: Frame[] = []

  registerFunction(id: string, handler: Handler) {
    this.functions.set(id, handler)
    return {}
  }

  observe(source: unknown, target: string) {
    this.observed.push({ source, target })
    return {}
  }

  async call(request: { function_id: string; payload: Frame }) {
    const { function_id: id, payload } = request
    if (id === 'state::get') return this.state.get(`${payload.scope}/${payload.key}`) ?? null
    if (id === 'state::set') {
      this.state.set(`${payload.scope}/${payload.key}`, payload.value)
      return { ok: true }
    }
    if (id === 'router::provider::register') {
      this.registrations.push(payload)
      return { ok: true, id: payload.id, registration_token: 'tok-1' }
    }
    throw new Error(`unexpected call ${id}`)
  }

  client(): IIIClient {
    return this as unknown as IIIClient
  }
}

class FakeWriter {
  readonly frames: Frame[] = []
  readonly stream = new EventEmitter()
  closed = false

  sendMessage(message: string): void {
    this.frames.push(JSON.parse(message))
  }

  close(): void {
    this.closed = true
  }

  types(): string[] {
    return this.frames.map((frame) => frame.type)
  }

  text(): string {
    return this.frames
      .filter((frame) => frame.type === 'text_delta')
      .map((frame) => frame.delta)
      .join('')
  }

  last(): Frame {
    return this.frames.at(-1) as Frame
  }
}

function setup(bin: string | (() => string) = FAKE_AGY) {
  const iii = new MockIII()
  const provider = new AntigravityProvider(iii.client(), createAntigravity({ bin }))
  provider.register()
  const fn = (name: string) => iii.functions.get(`provider::antigravity::${name}`) as Handler
  return {
    iii,
    provider,
    stream: fn('stream'),
    abort: fn('abort'),
    status: fn('status'),
    refreshModels: fn('refresh_models'),
  }
}

const userTurn = (text: string) => [{ role: 'user', content: [{ type: 'text', text }], timestamp: 1 }]

/** Runs one turn on a fresh provider and returns the writer. */
async function turn(input: Frame): Promise<FakeWriter> {
  const { stream } = setup()
  const writer = new FakeWriter()
  await stream({ writer_ref: writer, model: 'antigravity/default', ...input })
  return writer
}

const AGENT_CALL = {
  name: 'agent_call',
  description: 'Call any iii function.',
  parameters: { type: 'object', properties: { function: { type: 'string' }, payload: { type: 'object' } } },
}
const WORKERS_LIST = { name: 'engine::workers::list', description: 'List workers.' }

test('registers with a static catalog and persists the router token', async () => {
  const { iii, provider } = setup()
  await provider.declareOnce()
  const declaration = iii.registrations.at(-1) as Frame
  assert.equal(declaration.id, 'antigravity')
  assert.equal(declaration.worker_id, 'provider-antigravity')
  assert.equal(declaration.credential_optional, true)
  assert.deepEqual(
    declaration.models.map((model: Frame) => model.id),
    ['antigravity/default', 'antigravity/fake-pro', 'antigravity/fake-flash'],
  )
  assert.ok(
    declaration.models.every((model: Frame) => model.provider === 'antigravity' && model.supports_tools === true),
  )
  const [, pro, flash] = declaration.models as Frame[]
  assert.equal(pro.display_name, 'Fake Pro')
  assert.deepEqual(pro.reasoning_efforts, [{ effort: 'low' }, { effort: 'high' }])
  assert.equal(pro.supports_thinking, true)
  assert.equal(pro.supports_thinking_off, false)
  assert.equal(flash.supports_thinking, false)
  assert.equal(flash.reasoning_efforts, undefined)
  assert.ok(
    declaration.models.every((model: Frame) => model.supports_vision === true),
    'agy default and fake models read images',
  )
  const [defaultModel] = declaration.models as Frame[]
  assert.equal(defaultModel.context_window, 1_048_576, 'agy starts on gemini-4-neon')
  assert.equal(defaultModel.input_limit, 1_048_576 - 64_000 - 20_000, "room for the output and agy's own prompt")
  assert.equal(pro.context_window, 131_072, 'an unknown family gets the smallest window seen')
  assert.equal(pro.input_limit, 131_072 - 64_000 - 20_000)
  assert.equal(iii.state.get('provider-antigravity/registration_token'), 'tok-1')
  await provider.declareOnce()
  assert.equal((iii.registrations.at(-1) as Frame).token, 'tok-1')
  assert.deepEqual(iii.observed[0], {
    source: { function_id: 'router::on-ready', capture: ['output'] },
    target: 'provider::antigravity::on_router_ready',
  })
})

test('streams a successful turn as router frames with usage', async () => {
  process.env.III_URL = 'ws://should-not-leak'
  const writer = await turn({
    model: 'antigravity/fake-pro',
    messages: userTurn('hi there'),
    system_prompt: 'Be brief.',
    resolution_key: 'r1',
  })
  assert.deepEqual(writer.types(), [
    'ping',
    'start',
    'text_start',
    'text_delta',
    'text_delta',
    'text_end',
    'usage',
    'stop',
    'done',
  ])
  const report = JSON.parse(writer.text())
  assert.deepEqual(report.args.slice(0, 2), ['acp', '--disable-telemetry'])
  assert.equal(report.modelId, 'fake-pro-high', 'no thinking_level: the family default effort')
  assert.equal(report.hooks, true, 'deny-all hook must be in the agy workspace')
  assert.deepEqual(report.iiiEnv, [], 'III_* must not reach agy')
  assert.match(report.prompt, /^<conversation>\n\[user\]\nhi there\n<\/conversation>$/)
  const append = report.meta.antigravity.systemPrompt.append
  assert.match(append, /You are the model behind an API/)
  assert.match(append, /You have no tools/)
  assert.match(append, /Be brief\.$/)
  assert.deepEqual(report.mcpServers, [], 'no functions offered: no MCP stub')
  assert.deepEqual(report.extraBlocks, [], 'no images: the conversation is the only block')
  const done = writer.last()
  assert.equal(done.type, 'done')
  assert.equal(done.message.stop_reason, 'end')
  assert.equal(done.message.provider, 'antigravity')
  assert.equal(done.message.model, 'antigravity/fake-pro')
  assert.equal(done.message.content[0].text, writer.text())
  assert.deepEqual(done.message.usage, { input: 100, output: 20, cache_read: 50, reasoning: 5 })
  assert.ok(Number.isInteger(done.message.timestamp))
  assert.equal(writer.closed, true)
})

test('thinking_level picks the agy variant of the family; an effort it lacks falls back', async () => {
  const model = async (thinking_level: string) =>
    JSON.parse((await turn({ model: 'antigravity/fake-pro', thinking_level, messages: userTurn('x') })).text()).modelId
  assert.equal(await model('low'), 'fake-pro-low')
  assert.equal(await model('xhigh'), 'fake-pro-high')
  assert.equal(await model('default'), 'fake-pro-high')
})

test('the default model skips session/set_model so agy keeps its own config', async () => {
  const writer = await turn({ messages: userTurn('x') })
  assert.equal(JSON.parse(writer.text()).modelId, null)
})

test('offered functions become tools of the iii MCP stub, with bus ids encoded', async () => {
  const writer = await turn({ messages: userTurn('x'), tools: [AGENT_CALL, WORKERS_LIST] })
  const report = JSON.parse(writer.text())
  assert.deepEqual(report.mcpServers, ['iii'])
  assert.deepEqual(report.tools, [
    { name: 'agent_call', description: 'Call any iii function.', inputSchema: AGENT_CALL.parameters },
    { name: 'engine__workers__list', description: 'List workers.', inputSchema: { type: 'object', properties: {} } },
  ])
  assert.match(report.meta.antigravity.systemPrompt.append, /tools of the `iii` MCP server/)
})

test('blocked calls to offered functions become native function calls and end the turn early', async () => {
  const started = Date.now()
  const writer = await turn({ messages: userTurn('SCENARIO:call'), tools: [AGENT_CALL, WORKERS_LIST] })
  assert.ok(Date.now() - started < 1_500, 'the turn is cancelled right after the calls, not answered')
  assert.deepEqual(writer.types(), [
    'ping',
    'start',
    'text_start',
    'text_delta',
    'text_end',
    'functioncall_start',
    'functioncall_delta',
    'functioncall_end',
    'functioncall_start',
    'functioncall_delta',
    'functioncall_end',
    'usage',
    'stop',
    'done',
  ])
  assert.equal(writer.text(), 'Vou listar.', 'the step reacting to the block is dropped')
  const done = writer.last().message
  assert.equal(done.stop_reason, 'function_call')
  const [, first, second] = done.content
  assert.equal(first.function_id, 'agent_call')
  assert.deepEqual(first.arguments, { function: 'engine::workers::list', payload: {} }, 'agy toolSummary is stripped')
  assert.match(first.id, /^call_/)
  assert.equal(second.function_id, 'engine::workers::list')
  assert.deepEqual(second.arguments, {})
  const delta = writer.frames.find((frame) => frame.type === 'functioncall_delta') as Frame
  assert.equal(delta.id, first.id)
  assert.deepEqual(JSON.parse(delta.delta), first.arguments)
})

test('agy built-in tools stay blocked: permission requests are refused and reported', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:builtin'), tools: [AGENT_CALL] })
  const done = writer.last().message
  assert.equal(done.stop_reason, 'end')
  assert.match(done.warnings[0], /run_command, write_to_file/)
  // Text before and after a blocked attempt comes from separate agent steps: separate blocks.
  assert.deepEqual(done.content, [
    { type: 'text', text: 'Let me check.' },
    { type: 'text', text: 'permission:deny' },
  ])
})

test('calls already made survive a failure of the step after them', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:callthenerror'), tools: [AGENT_CALL] })
  assert.equal(writer.types().includes('error'), false)
  const done = writer.last().message
  assert.equal(done.stop_reason, 'function_call')
  assert.equal(done.content[0].function_id, 'agent_call')
})

test('the agy records of the throwaway session are removed after the turn', async () => {
  const dataDir = mkdtempSync(join(tmpdir(), 'provider-antigravity-data-'))
  const own = '11111111-2222-4333-8444-555555555555' // the fake agent's session id
  const other = '99999999-2222-4333-8444-555555555555'
  for (const id of [own, other]) {
    mkdirSync(join(dataDir, 'brain', id), { recursive: true })
    mkdirSync(join(dataDir, 'conversations'), { recursive: true })
    mkdirSync(join(dataDir, 'annotations'), { recursive: true })
    writeFileSync(join(dataDir, 'conversations', `${id}.db`), 'x')
    writeFileSync(join(dataDir, 'annotations', `${id}.pbtxt`), 'x')
  }
  const iii = new MockIII()
  const provider = new AntigravityProvider(iii.client(), createAntigravity({ bin: FAKE_AGY, dataDir }))
  provider.register()
  const stream = iii.functions.get('provider::antigravity::stream') as Handler
  await stream({ writer_ref: new FakeWriter(), model: 'antigravity/default', messages: userTurn('x') })
  assert.equal(existsSync(join(dataDir, 'conversations', `${own}.db`)), false)
  assert.equal(existsSync(join(dataDir, 'brain', own)), false)
  assert.equal(existsSync(join(dataDir, 'annotations', `${own}.pbtxt`)), false)
  assert.equal(existsSync(join(dataDir, 'conversations', `${other}.db`)), true, 'other sessions are left alone')
  assert.equal(existsSync(join(dataDir, 'brain', other)), true)
})

test('agent thoughts stream as a thinking block ahead of the text', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:thought') })
  assert.deepEqual(writer.types().slice(1, 8), [
    'start',
    'thinking_start',
    'thinking_delta',
    'thinking_end',
    'text_start',
    'text_delta',
    'text_end',
  ])
  assert.deepEqual(writer.last().message.content, [
    { type: 'thinking', text: 'Weighing it.' },
    { type: 'text', text: 'Done.' },
  ])
})

test('max_tokens ends the turn with stop_reason length', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:maxtokens') })
  assert.equal(writer.last().message.stop_reason, 'length')
})

test('a quota error is one permanent error frame, so the router does not respawn agy', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:quota') })
  assert.deepEqual(writer.types(), ['ping', 'error'])
  const { error } = writer.last()
  assert.equal(error.error_kind, 'permanent')
  assert.match(error.error_message, /quota/i)
})

test('a failed token write keeps the minted token for the next register', async () => {
  // No register(): its background declare would race this test for the failing write.
  const iii = new MockIII()
  const provider = new AntigravityProvider(iii.client(), createAntigravity({ bin: FAKE_AGY }))
  const call = iii.call.bind(iii)
  let failWrites = 1
  iii.call = async (request) => {
    if (request.function_id === 'state::set' && failWrites-- > 0) throw new Error('state timeout')
    return call(request)
  }
  await assert.rejects(provider.declareOnce(), /state timeout/)
  await provider.declareOnce()
  assert.equal((iii.registrations.at(-1) as Frame).token, 'tok-1')
  assert.equal(iii.state.get('provider-antigravity/registration_token'), 'tok-1')
})

async function waitForText(writer: FakeWriter): Promise<void> {
  for (let i = 0; i < 200 && !writer.types().includes('text_delta'); i += 1) {
    await new Promise((resolve) => setTimeout(resolve, 25))
  }
}

test('a worker shutdown ends a running turn as a retryable error, not a user cancel', async () => {
  const { stream, provider } = setup()
  const writer = new FakeWriter()
  const running = stream({ writer_ref: writer, model: 'antigravity/default', messages: userTurn('SCENARIO:hang') })
  await waitForText(writer)
  await provider.close()
  await running
  assert.equal(writer.last().type, 'error')
  assert.equal(writer.last().error.error_kind, 'transient')
})

test('an abort before agy starts never spawns it', async () => {
  const agent = createAntigravity({ bin: FAKE_AGY })
  const controller = new AbortController()
  const noop = () => undefined
  const run = agent.run({
    model: 'default',
    prompt: [{ type: 'text', text: 'SCENARIO:hang' }],
    tools: [],
    signal: controller.signal,
    onText: noop,
    onThinking: noop,
    onCall: noop,
    onToolAttempt: noop,
  })
  controller.abort() // lands while the workspace is being written
  assert.deepEqual(await run, { ok: false, aborted: true })
})

test('a crash before the answer is transient', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:crash') })
  assert.equal(writer.last().error.error_kind, 'transient')
  assert.match(writer.last().error.error_message, /panic/)
})

test('router abort by resolution_key stops agy and ends the turn aborted', async () => {
  const { stream, abort } = setup()
  const writer = new FakeWriter()
  const running = stream({
    writer_ref: writer,
    model: 'antigravity/default',
    messages: userTurn('SCENARIO:hang'),
    resolution_key: 'r-hang',
  })
  await waitForText(writer)
  assert.deepEqual(await abort({ request_id: 'r-hang' }), { aborted: true })
  await running
  assert.equal(writer.last().type, 'done')
  assert.equal(writer.last().message.stop_reason, 'aborted')
  assert.deepEqual(await abort({ request_id: 'r-hang' }), { aborted: false })
})

test('a closed channel stops agy', async () => {
  const { stream } = setup()
  const writer = new FakeWriter()
  const running = stream({ writer_ref: writer, model: 'antigravity/default', messages: userTurn('SCENARIO:hang') })
  await waitForText(writer)
  writer.stream.emit('close')
  await running
  assert.equal(writer.last().message.stop_reason, 'aborted')
})

test('a missing binary is a permanent error that says how to install agy on this host', async () => {
  const { stream } = setup('/nonexistent/agy')
  const writer = new FakeWriter()
  await stream({ writer_ref: writer, model: 'antigravity/default', messages: userTurn('x') })
  const { error } = writer.last()
  assert.equal(error.error_kind, 'permanent')
  assert.match(error.error_message, /not found \(\/nonexistent\/agy\)/)
  assert.ok(
    error.error_message.startsWith(`The Antigravity CLI is not installed on ${hostname()} `),
    error.error_message,
  )
  assert.ok(error.error_message.includes(`\`${INSTALL_COMMAND}\``))
  assert.match(error.error_message, /Settings > Antigravity/)
})

test('a signed-out agy fails a turn as auth_expired with the sign-in command for this host', async () => {
  const { stream } = setup(FAKE_AGY_SIGNED_OUT)
  const writer = new FakeWriter()
  await stream({ writer_ref: writer, model: 'antigravity/default', messages: userTurn('x') })
  const { error } = writer.last()
  assert.equal(error.error_kind, 'auth_expired')
  assert.ok(
    error.error_message.startsWith(
      `The Antigravity CLI is not signed in on ${hostname()}. Run \`${FAKE_AGY_SIGNED_OUT} acp --login\``,
    ),
    error.error_message,
  )
  assert.match(error.error_message, /Please sign in/, "agy's own text stays as the detail")
})

test('status reports the host, binary, sign-in, models and registration', async () => {
  const { provider, status } = setup()
  await provider.refresh()
  const result = await status({})
  assert.equal(result.host, hostname())
  assert.deepEqual(result.binary, { path: FAKE_AGY, source: 'setting', version: '9.9.9', error: null })
  assert.equal(result.signed_in, true)
  assert.equal(result.models.count, 3)
  assert.equal(result.models.error, null)
  assert.equal(result.registered, true)
  assert.equal(result.last_turn_error, null)
  assert.equal(result.login.command, `${FAKE_AGY} acp --login`)
})

test('status credential hints follow the docs: an API key needs modelProvider gemini; no key value leaks', async () => {
  const dataDir = mkdtempSync(join(tmpdir(), 'provider-antigravity-data-'))
  const provider = new AntigravityProvider(new MockIII().client(), createAntigravity({ bin: FAKE_AGY, dataDir }))
  const credentials = async () => (await provider.status()).credentials as Record<string, boolean>
  const saved = { GEMINI_API_KEY: process.env.GEMINI_API_KEY, AGY_ADC_AUTH: process.env.AGY_ADC_AUTH }
  try {
    delete process.env.GEMINI_API_KEY
    delete process.env.AGY_ADC_AUTH
    assert.deepEqual(await credentials(), { token_file: false, api_key: false, adc: false })
    process.env.GEMINI_API_KEY = 'test-key-value-not-to-leak'
    assert.equal((await credentials()).api_key, false, 'GEMINI_API_KEY alone has no effect')
    writeFileSync(join(dataDir, 'settings.json'), '{ not json')
    assert.equal((await credentials()).api_key, false, 'a broken settings.json reads as unset')
    writeFileSync(join(dataDir, 'settings.json'), JSON.stringify({ modelProvider: 'gemini' }))
    writeFileSync(join(dataDir, 'antigravity-oauth-token'), 'x')
    process.env.AGY_ADC_AUTH = 'true'
    const result = await provider.status()
    assert.deepEqual(result.credentials, { token_file: true, api_key: true, adc: true })
    assert.doesNotMatch(JSON.stringify(result), /test-key-value-not-to-leak/)
    delete process.env.GEMINI_API_KEY
    assert.equal((await credentials()).api_key, false, 'modelProvider gemini without a key')
  } finally {
    for (const [key, value] of Object.entries(saved)) {
      if (value === undefined) delete process.env[key]
      else process.env[key] = value
    }
  }
})

test('a signed-out agy still registers the default model and reads as signed out', async () => {
  const { iii, provider, status } = setup(FAKE_AGY_SIGNED_OUT)
  await provider.refresh()
  assert.deepEqual(
    iii.registrations.at(-1)?.models.map((model: Frame) => model.id),
    ['antigravity/default'],
  )
  const result = await status({})
  assert.equal(result.signed_in, false)
  assert.equal(result.models.error_kind, 'auth_expired')
  assert.match(result.models.error, /Please sign in/)
  assert.ok(result.models.error.includes(`not signed in on ${hostname()}. Run \`${FAKE_AGY_SIGNED_OUT} acp --login\``))
  assert.equal(result.models.count, 1)
})

test('status with a missing binary reports it and leaves sign-in unknown', async () => {
  const { provider, status } = setup('/nonexistent/agy')
  await provider.refresh()
  const result = await status({})
  assert.match(result.binary.error, /not found \(\/nonexistent\/agy\)/)
  assert.equal(result.binary.version, null)
  assert.equal(result.signed_in, null)
  assert.equal(result.models.error_kind, 'permanent')
  assert.match(result.models.error, /not installed on/)
})

test('a changed agy path applies on refresh_models, with no restart', async () => {
  let current = '/nonexistent/agy'
  const { iii, provider, status, refreshModels } = setup(() => current)
  await provider.refresh()
  const before = iii.registrations.length
  current = FAKE_AGY
  assert.deepEqual(await refreshModels({}), { count: 3 })
  assert.equal(iii.registrations.length, before + 1)
  assert.equal((await status({})).binary.path, FAKE_AGY)
})

test('the last turn error is kept until a turn succeeds', async () => {
  const { stream, status } = setup()
  await stream({ writer_ref: new FakeWriter(), model: 'antigravity/default', messages: userTurn('SCENARIO:quota') })
  const failed = (await status({})).last_turn_error
  assert.equal(failed.kind, 'permanent')
  assert.match(failed.message, /quota/i)
  await stream({ writer_ref: new FakeWriter(), model: 'antigravity/default', messages: userTurn('x') })
  assert.equal((await status({})).last_turn_error, null)
})

test('signedIn: a newer auth failure of a turn wins over an older good listing', () => {
  assert.equal(signedIn({ ok: true, at: 1 }, { ok: false, at: 2, kind: 'auth_expired' }), false)
  assert.equal(signedIn({ ok: true, at: 3 }, { ok: false, at: 2, kind: 'auth_expired' }), true)
  assert.equal(signedIn({ ok: false, at: 1, kind: 'permanent' }, null), null)
  assert.equal(signedIn(null, null), null)
})

test('invalid input reports a permanent error on the channel', async () => {
  const writer = await turn({ messages: 'nope' })
  assert.deepEqual(writer.types(), ['ping', 'error'])
  assert.equal(writer.last().error.error_kind, 'permanent')
})

test('the per-turn workspace is removed after the turn', async () => {
  const writer = await turn({ messages: userTurn('SCENARIO:echo') })
  assert.equal(existsSync(JSON.parse(writer.text()).cwd), false)
})

test('images reach the agent as ACP image blocks after the conversation', async () => {
  const messages = [
    {
      role: 'user',
      content: [
        { type: 'text', text: 'what is this?' },
        { type: 'image', mime: 'image/png', data: 'iVBO' },
      ],
    },
  ]
  const report = JSON.parse((await turn({ messages })).text())
  assert.match(report.prompt, /\[user\]\nwhat is this\?\n\[image 1\]/)
  assert.deepEqual(report.extraBlocks, [
    { type: 'text', text: '[image 1]' },
    { type: 'image', mimeType: 'image/png', data: 'iVBO' },
  ])
})

test('renderPrompt flattens calls and results with their ids, numbers images, and drops thinking', () => {
  const [conversation, ...images] = renderPrompt([
    {
      role: 'user',
      content: [
        { type: 'text', text: 'look' },
        { type: 'image', mime: 'image/png', data: 'AA' },
      ],
    },
    {
      role: 'assistant',
      content: [
        { type: 'thinking', text: 'secret scratch' },
        { type: 'function_call', id: 'c1', function_id: 'fs::read', arguments: { path: 'a' } },
      ],
    },
    {
      role: 'function_result',
      function_call_id: 'c1',
      function_id: 'fs::read',
      is_error: true,
      content: [
        { type: 'text', text: 'no such file' },
        { type: 'image', mime: 'image/jpeg', data: 'BB' },
      ],
    },
    { role: 'user', content: [{ type: 'image', mime: 'image/png', attachment_id: 'a1' }] },
  ])
  const prompt = conversation.type === 'text' ? conversation.text : ''
  assert.match(prompt, /\[user\]\nlook\n\[image 1\]/)
  assert.match(prompt, /\[called fs::read \(call c1\) with \{"path":"a"\}\]/)
  assert.match(prompt, /\[function_result\]\n\[error from fs::read \(call c1\)\]\nno such file\n\[image 2\]/)
  assert.match(prompt, /\[user\]\n\[image omitted\]/, 'an image without data cannot be sent')
  assert.doesNotMatch(prompt, /secret scratch/)
  assert.deepEqual(images, [
    { type: 'text', text: '[image 1]' },
    { type: 'image', mimeType: 'image/png', data: 'AA' },
    { type: 'text', text: '[image 2]' },
    { type: 'image', mimeType: 'image/jpeg', data: 'BB' },
  ])
})
