import { expect, test } from 'vitest'
import { Place } from './support.ts'

test('text, thinking and tool calls come in order, before the answer', async () => {
  const place = new Place(`
    export async function turn({ tell }) {
      const shell = { type: 'shell', args: { command: 'npm test' } }
      await tell({ type: 'thinking-delta', text: 'Hm' })
      await tell({ type: 'text-delta', text: 'I run ' })
      await tell({ type: 'text-delta', text: 'it.' })
      await tell({ type: 'partial-tool-call', callId: 'c1', toolCall: { type: 'shell', args: { command: 'npm' } } })
      await tell({ type: 'tool-call-started', callId: 'c1', toolCall: shell })
      await tell({ type: 'shell-tool-call-delta', callId: 'c1', stream: 'stdout', content: 'ok\\n' })
      const value = { exitCode: 0, signal: '', stdout: 'ok\\n', stderr: '', executionTime: 5 }
      await tell({ type: 'tool-call-completed', callId: 'c1', toolCall: { ...shell, result: { status: 'success', value } } })
      await tell({ type: 'something-new', data: 1 })
      await tell(null)
      await tell({ type: 'text-delta', text: 'Done.' })
    }`)
  const running = place.start()
  const answer = await running.prompt(await running.ready())
  expect(answer.result).toEqual({ stopReason: 'end_turn' })
  expect(running.lines.at(-1)).toContain('end_turn')
  const card = { title: 'npm test', kind: 'execute', rawInput: { command: 'npm test' } }
  const content = (text: string) => ({ type: 'text', text })
  expect(running.updates()).toEqual([
    { sessionUpdate: 'agent_thought_chunk', content: content('Hm') },
    { sessionUpdate: 'agent_message_chunk', content: content('I run ') },
    { sessionUpdate: 'agent_message_chunk', content: content('it.') },
    { sessionUpdate: 'tool_call', toolCallId: 'c1', ...card, status: 'in_progress' },
    {
      sessionUpdate: 'tool_call_update',
      toolCallId: 'c1',
      _meta: { terminal_output: { terminal_id: 'c1', data: 'ok\n' } },
    },
    {
      sessionUpdate: 'tool_call_update',
      toolCallId: 'c1',
      ...card,
      status: 'completed',
      content: [{ type: 'content', content: content('ok\n') }],
    },
    { sessionUpdate: 'agent_message_chunk', content: content('Done.') },
  ])
})

test('a file that is linked goes as its path', async () => {
  const place = new Place()
  const running = place.start()
  const sessionId = await running.ready()
  const prompt = [
    { type: 'text', text: 'Read' },
    { type: 'resource_link', name: 'a b', uri: 'file:///tmp/a%20b.txt' },
  ]
  await running.ask('session/prompt', { sessionId, prompt })
  expect(place.calls('send')[0]!.message).toBe('Read\n/tmp/a b.txt')
  const picture = [{ type: 'image', data: 'QUJD', mimeType: 'image/png' }]
  expect((await running.ask('session/prompt', { sessionId, prompt: picture })).error.code).toBe(-32602)
})

test('what the SDK prints never lands on standard output', async () => {
  const place = new Place(`
    console.log('at load')
    export function turn() {
      console.info('info'); process.stdout.write('written\\n')
    }`)
  const running = place.start()
  await running.prompt(await running.ready())
  // Each line was read as JSON when it came.
  expect(running.lines).toHaveLength(4)
  expect(running.stderr).toBe('at load\ninfo\nwritten\n')
})

const WAITS = `
  export async function turn({ message, tell, stop }) {
    await tell({ type: 'text-delta', text: message })
    if (message === 'quick') return
    await new Promise((done) => stop.addEventListener('abort', () => message !== 'deaf' && done()))
    await tell({ type: 'text-delta', text: ' stopped' })
    if (message === 'throws') throw new Error('aborted')
  }`

test.each(['waits', 'throws'])('a stop ends the turn once the run is over: %s', async (message) => {
  const place = new Place(WAITS)
  const running = place.start()
  const sessionId = await running.ready()
  const answer = running.prompt(sessionId, message)
  await running.until(() => running.updates().length === 1)
  expect((await running.prompt(sessionId, 'quick')).error.message).toContain('still working')
  running.send({ method: 'session/cancel', params: { sessionId } })
  expect((await answer).result).toEqual({ stopReason: 'cancelled' })
  expect(running.updates().at(-1)!.content.text).toBe(' stopped')
  expect(place.calls('cancel')).toHaveLength(1)
  // The next message goes on as usual.
  await running.prompt(sessionId, 'quick')
  expect(place.calls('send').at(-1)!.send).toEqual({ model: { id: 'auto' } })
})

test('a stop the run never answers ends the turn after 10 s, and the next one ends that run', async () => {
  const place = new Place(WAITS)
  const running = place.start()
  const sessionId = await running.ready()
  const answer = running.prompt(sessionId, 'deaf')
  await running.until(() => running.updates().length === 1)
  const start = Date.now()
  running.send({ method: 'session/cancel', params: { sessionId } })
  expect((await answer).result).toEqual({ stopReason: 'cancelled' })
  expect(Date.now() - start).toBeGreaterThan(9900)
  expect((await running.prompt(sessionId, 'quick')).result).toEqual({ stopReason: 'end_turn' })
  expect((await running.prompt(sessionId, 'quick')).result).toEqual({ stopReason: 'end_turn' })
  const local = place.calls('send').map(({ send }) => send.local)
  expect(local).toEqual([undefined, { force: true }, undefined])
}, 20_000)

test.each([
  ['a limit', "throw new errors.RateLimitError('Usage limit exceeded')", -32603, 'Usage limit exceeded'],
  ['a lost connection', "throw new errors.NetworkError('Service unavailable')", -32603, 'Service unavailable'],
  ['a sign-in that ran out', "throw new errors.AuthenticationError('Invalid API key')", -32000, 'Invalid API key'],
  ['a run that failed', "return { status: 'error', error: { message: 'It broke' } }", -32603, 'It broke'],
  [
    'a run whose sign-in ran out',
    "return { status: 'error', error: { message: 'Log in', code: 'unauthenticated' } }",
    -32000,
    'Log in',
  ],
  ['no reason', "return { status: 'error' }", -32603, 'Cursor ended this without saying why.'],
])("%s ends the turn with Cursor's sentence, and is not tried again", async (_, end, code, message) => {
  const place = new Place(`export async function turn({ errors }) { ${end} }`)
  const running = place.start()
  expect((await running.prompt(await running.ready())).error).toEqual({ code, message })
  expect(place.calls('send')).toHaveLength(1)
})

test('a sign-in Cursor refuses at the start asks for a new one', async () => {
  const place = new Place(
    `export const create = ({ errors }) => { throw new errors.AuthenticationError('Invalid API key') }`,
  )
  const running = place.start()
  await running.signIn()
  expect((await running.open()).error).toEqual({ code: -32000, message: 'Invalid API key' })
})

test('a crash of the SDK fails the turn and ends the process; a lost promise does not', async () => {
  const place = new Place(`
    export async function turn({ message, stop }) {
      if (message === 'lost') { Promise.reject(new Error('nobody waits')); return }
      setTimeout(() => { throw new Error('it fell over') })
      await new Promise((done) => stop.addEventListener('abort', done))
    }`)
  const running = place.start()
  const sessionId = await running.ready()
  expect((await running.prompt(sessionId, 'lost')).result).toEqual({ stopReason: 'end_turn' })
  const { error } = await running.prompt(sessionId, 'crash')
  expect(error).toEqual({ code: -32603, message: 'The Cursor SDK crashed: it fell over' })
  expect(await running.exit).toBe(1)
  expect(running.stderr).toContain('nobody waits')
  expect(running.stderr).toContain('it fell over')
  expect(place.calls('disposed')).toHaveLength(1)
})

test.each(['the end of input', 'SIGTERM'])('%s closes the agent, then the process', async (how) => {
  const place = new Place(`${WAITS}
    export const dispose = () => new Promise((done) => setTimeout(done, 300))`)
  const running = place.start()
  const sessionId = await running.ready()
  void running.prompt(sessionId, 'deaf')
  await running.until(() => running.updates().length === 1)
  if (how === 'SIGTERM') running.child.kill('SIGTERM')
  else running.child.stdin!.end()
  expect(await running.exit).toBe(0)
  expect(place.calls('disposed')).toHaveLength(1)
})

test('an agent that does not close is left after less than 3 s', async () => {
  const place = new Place('export const turn = () => {}; export const dispose = () => new Promise(() => {})')
  const running = place.start()
  await running.ready()
  const start = Date.now()
  running.child.stdin!.end()
  expect(await running.exit).toBe(0)
  expect(Date.now() - start).toBeLessThan(3000)
})

test('a closed session is gone', async () => {
  const place = new Place()
  const running = place.start()
  const sessionId = await running.ready()
  expect((await running.ask('session/close', { sessionId })).result).toEqual({})
  expect(place.calls('disposed')).toHaveLength(1)
  expect((await running.prompt(sessionId)).error.code).toBe(-32002)
})
