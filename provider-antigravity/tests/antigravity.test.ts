import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { homedir, hostname, tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { encodeToolName } from '../src/acp.ts'
import {
  agyModelId,
  agyTurnResult,
  childEnv,
  classifyAgyError,
  contextWindow,
  groupModels,
  HOOKS_JSON,
  parseModelList,
  resolveAgyBinary,
} from '../src/antigravity.ts'

test('parseModelList reads `agy models` rows and skips the banner', () => {
  const rows = parseModelList(
    'Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5-low\tClaude Opus 5.5 (Low)\n\n',
  )
  assert.deepEqual(rows, [
    { id: 'gemini-4-neon-high', label: 'Gemini 4 Neon (High)' },
    { id: 'claude-opus-5-5-low', label: 'Claude Opus 5.5 (Low)' },
  ])
})

test("groupModels folds effort variants into one family, like agy's own switcher", () => {
  const rows = parseModelList(
    [
      'gemini-4-neon-high\tGemini 4 Neon (High)',
      'gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)',
      'gemini-4-neon-low\tGemini 4 Neon (Low)',
      'gemini-pro-orchestrator-neon\tOrchestrator (Neon)',
      'gpt-oss-120b-medium\tGPT-OSS 120B (Medium)',
    ].join('\n'),
  )
  assert.deepEqual(groupModels(rows), [
    {
      id: 'gemini-4-neon',
      label: 'Gemini 4 Neon',
      efforts: ['low', 'high', 'xhigh'],
      vision: true,
      contextWindow: 1_048_576,
    },
    { id: 'gemini-pro-orchestrator-neon', label: 'Orchestrator (Neon)', vision: true, contextWindow: 1_048_576 },
    { id: 'gpt-oss-120b', label: 'GPT-OSS 120B', efforts: ['medium'], vision: false, contextWindow: 131_072 },
  ])
})

test('contextWindow matches what agy reports per family, and is small for an unknown one', () => {
  assert.equal(contextWindow('gemini-3.8-flash'), 1_048_576)
  assert.equal(contextWindow('claude-opus-5-5'), 1_000_000)
  assert.equal(contextWindow('gpt-oss-120b'), 131_072)
  assert.equal(contextWindow('some-new-family'), 131_072)
})

test('agyModelId maps a family and effort to the agy id', () => {
  const families = [
    { id: 'gemini-4-neon', label: 'Gemini 4 Neon', efforts: ['low', 'medium', 'high', 'xhigh'] },
    { id: 'gpt-oss-120b', label: 'GPT-OSS 120B', efforts: ['medium'] },
  ]
  assert.equal(agyModelId('gemini-4-neon', 'xhigh', families), 'gemini-4-neon-xhigh')
  assert.equal(agyModelId('gemini-4-neon', 'minimal', families), 'gemini-4-neon-low')
  assert.equal(agyModelId('gemini-4-neon', undefined, families), 'gemini-4-neon-high')
  assert.equal(agyModelId('gpt-oss-120b', 'high', families), 'gpt-oss-120b-medium')
  assert.equal(agyModelId('gemini-4-neon-low', 'high', families), 'gemini-4-neon-low', 'exact agy ids still work')
  assert.equal(agyModelId('default', 'high', families), 'default')
})

test('classifyAgyError: subscription quota is permanent, short limits retry, deterministic failures do not', () => {
  assert.deepEqual(classifyAgyError('Individual quota reached. Resets in 0s.', true), { kind: 'permanent' })
  assert.deepEqual(classifyAgyError('RESOURCE_EXHAUSTED (code 429): per-minute limit', true), { kind: 'rate_limited' })
  assert.deepEqual(classifyAgyError('HTTP 429 too many requests'), { kind: 'rate_limited' })
  assert.deepEqual(classifyAgyError('UNAUTHENTICATED (401)'), { kind: 'auth_expired' })
  assert.deepEqual(classifyAgyError('Authentication required'), { kind: 'auth_expired' })
  assert.deepEqual(classifyAgyError('error: unknown flag: --frobnicate', true), { kind: 'permanent' })
  assert.deepEqual(classifyAgyError('model not found'), { kind: 'permanent' })
  assert.deepEqual(classifyAgyError('stream reset', true), { kind: 'transient' })
})

test('classifyAgyError: a signed-out `agy models` is an auth failure', () => {
  const stderr =
    'agy models exited with 1: Error: Please sign in to view available models. Launch the CLI without arguments to sign in.'
  assert.deepEqual(classifyAgyError(stderr), { kind: 'auth_expired' })
})

test('resolveAgyBinary: the saved setting wins over AGY_BIN, then the usual places', () => {
  assert.deepEqual(resolveAgyBinary(' /opt/agy ', { AGY_BIN: '/env/agy' }), { path: '/opt/agy', source: 'setting' })
  assert.deepEqual(resolveAgyBinary('', { AGY_BIN: '/env/agy' }), { path: '/env/agy', source: 'env' })
  const auto = resolveAgyBinary('', {})
  assert.ok(
    (auto.source === 'home' && auto.path === join(homedir(), '.local', 'bin', 'agy')) ||
      (auto.source === 'path' && auto.path === 'agy'),
  )
})

test('agyTurnResult: calls win over the cancel, a crash retries, a refusal does not', () => {
  const usage = { input: 1 }
  assert.deepEqual(agyTurnResult({ kind: 'done', stopReason: 'cancelled', usage, calls: 2 }, 'agy'), {
    ok: true,
    usage,
  })
  assert.deepEqual(agyTurnResult({ kind: 'done', stopReason: 'max_tokens', usage, calls: 0 }, 'agy'), {
    ok: true,
    usage,
    truncated: true,
  })
  assert.equal(agyTurnResult({ kind: 'done', stopReason: 'refusal', calls: 0 }, 'agy').ok, false)
  const crash = agyTurnResult({ kind: 'failed', message: 'agent exited with 1', rpcError: false, stderr: '' }, 'agy')
  assert.equal(!crash.ok && !crash.aborted && crash.kind, 'transient')
  const rpc = agyTurnResult({ kind: 'failed', message: 'bad request', rpcError: true, stderr: '' }, 'agy')
  assert.equal(!rpc.ok && !rpc.aborted && rpc.kind, 'permanent')
  const spawnError = Object.assign(new Error('spawn agy EACCES'), { code: 'EACCES' })
  const noExec = agyTurnResult(
    { kind: 'failed', message: 'spawn agy EACCES', rpcError: false, stderr: '', spawnError },
    '/x/agy',
  )
  assert.deepEqual(noExec, {
    ok: false,
    kind: 'permanent',
    message: `agy binary not usable: EACCES (/x/agy) on ${hostname()}; set the agy path in Settings > Antigravity or AGY_BIN`,
  })
})

test('HOOKS_JSON denies every tool with a PreToolUse hook', () => {
  const hooks = JSON.parse(HOOKS_JSON)['provider-antigravity-deny-all'].PreToolUse[0]
  assert.equal(hooks.matcher, '*')
  assert.match(hooks.hooks[0].command, /"decision":"deny"/)
})

test('childEnv passes the keyring and documented sign-in variables, and drops III_* and other secrets', () => {
  const env = childEnv({
    HOME: '/h',
    PATH: '/bin',
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/run/bus',
    AGY_ADC_AUTH: 'true',
    GOOGLE_CLOUD_QUOTA_PROJECT: 'p',
    III_URL: 'ws://x',
    III_TOKEN: 's',
    OPENAI_API_KEY: 'k',
  })
  assert.deepEqual(env, {
    HOME: '/h',
    PATH: '/bin',
    DBUS_SESSION_BUS_ADDRESS: 'unix:path=/run/bus',
    AGY_ADC_AUTH: 'true',
    GOOGLE_CLOUD_QUOTA_PROJECT: 'p',
  })
})

test('encodeToolName turns bus ids into valid tool names', () => {
  assert.equal(encodeToolName('engine::functions::list'), 'engine__functions__list')
  assert.equal(encodeToolName('agent_call'), 'agent_call')
})

test('the MCP stub lists the declared tools and refuses to run them', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'provider-antigravity-stub-'))
  const file = join(dir, 'tools.json')
  const tools = [{ name: 'agent_call', description: 'd', inputSchema: { type: 'object' } }]
  writeFileSync(file, JSON.stringify(tools))
  const stub = join(dirname(fileURLToPath(import.meta.url)), '..', 'src', 'mcp-stub.ts')
  const child = spawn(process.execPath, [stub, file], { stdio: ['pipe', 'pipe', 'inherit'] })
  const lines = createInterface({ input: child.stdout })
  const ask = (id: number, method: string, params: unknown = {}) =>
    new Promise<any>((resolve) => {
      lines.on('line', (line) => {
        const message = JSON.parse(line)
        if (message.id === id) resolve(message.result)
      })
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`)
    })
  try {
    assert.equal((await ask(1, 'initialize', { protocolVersion: '2025-11-25' })).protocolVersion, '2025-11-25')
    assert.deepEqual((await ask(2, 'tools/list')).tools, tools)
    assert.equal((await ask(3, 'tools/call', { name: 'agent_call', arguments: {} })).isError, true)
    assert.deepEqual(await ask(4, 'server/discover'), {})
  } finally {
    child.kill()
  }
})
