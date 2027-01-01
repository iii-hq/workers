import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()
let connection: (state: string) => void
const offConnection = vi.fn()

beforeEach(() => {
  call.mockReset()
  offConnection.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({
    browserId: 'test',
    call,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: (listener: typeof connection) => {
      connection = listener
      return offConnection
    },
  } as never)
})

it('a queue that could not be read is not an empty one', async () => {
  call.mockRejectedValue({ code: 'connection_lost', message: 'lost' })
  await expect(realBackend.listQueued?.('s')).rejects.toMatchObject({
    code: 'connection_lost',
  })
  call.mockResolvedValue(null)
  await expect(realBackend.listQueued?.('s')).resolves.toEqual([])
})

it('asks for the queue again after a reconnect, until it is let go', async () => {
  const onEvent = vi.fn()
  const off = realBackend.onQueuedMessage?.('s', onEvent)
  await vi.waitFor(() => expect(connection).toBeDefined())
  connection('reconnecting')
  expect(onEvent).not.toHaveBeenCalled()
  connection('connected')
  expect(onEvent).toHaveBeenCalledOnce()
  off?.()
  expect(offConnection).toHaveBeenCalledOnce()
})

it('says which queued messages are held', async () => {
  const row = (entry_id: string, more = {}) => ({
    entry_id,
    message: { role: 'user', content: [{ type: 'text', text: entry_id }] },
    queued_at: 1,
    ...more,
  })
  call.mockResolvedValue({ queued: [row('a', { held: true }), row('b')] })
  const rows = await realBackend.listQueued?.('s')
  expect(rows?.map(({ id, held }) => [id, held])).toEqual([
    ['a', true],
    ['b', undefined],
  ])
})

it('says which queued messages the running turn reads', async () => {
  const row = (entry_id: string, more = {}) => ({
    entry_id,
    message: { role: 'user', content: [{ type: 'text', text: entry_id }] },
    queued_at: 1,
    ...more,
  })
  const queued = [
    row('held', { held: true }),
    row('joins'),
    row('later', { after_turn: true }),
    row('/clear', { alone: {} }),
    row('of the new session'),
  ]
  const joining = async (status: string) => {
    call.mockResolvedValue({ status, queued })
    const rows = await realBackend.listQueued?.('s')
    return rows?.filter((each) => each.joins).map((each) => each.id)
  }
  expect(await joining('running')).toEqual(['joins'])
  expect(await joining('awaiting_functions')).toEqual(['joins'])
  expect(await joining('completed')).toEqual([])
})

it('resumes what is held', async () => {
  call.mockResolvedValue({ resumed: 2 })
  await expect(realBackend.resumeQueued?.('s')).resolves.toBe(2)
  expect(call).toHaveBeenCalledWith(
    'harness::resume_queued',
    { session_id: 's' },
    expect.anything(),
  )
})

it.each([
  ['max', { provider_options: { openai: { reasoning_effort: 'max' } } }],
  ['default', { provider_options: {} }],
  [undefined, {}],
] as const)(
  'goes on with the effort picked since: %s',
  async (thinkingLevel, sent) => {
    call.mockResolvedValue({})
    const model = 'openai::gpt-6-astra'
    await realBackend.resumeTurn?.('s', { turnId: 't', model, thinkingLevel })
    expect(call).toHaveBeenCalledWith(
      'harness::resume',
      {
        session_id: 's',
        turn_id: 't',
        provider: 'openai',
        model: 'gpt-6-astra',
        ...sent,
      },
      expect.anything(),
    )
  },
)

describe('an edit whose answer is lost', () => {
  const edit = () => realBackend.editQueued?.('s', 'e', 'new words')
  const lost = new Error('invocation timed out')

  it.each([
    ['is saved once more, and was there', [lost, { updated: true }], true],
    ['is not asked for twice when it answers', [{ updated: false }], false],
  ])('%s', async (_name, answers, expected) => {
    for (const answer of answers) {
      if (answer instanceof Error) call.mockRejectedValueOnce(answer)
      else call.mockResolvedValueOnce(answer)
    }
    await expect(edit()).resolves.toBe(expected)
    expect(call).toHaveBeenCalledTimes(answers.length)
  })

  it.each([
    ['the message is gone by then', { updated: false }],
    ['the second answer is lost too', lost],
  ])('is unclear when %s', async (_name, second) => {
    call.mockRejectedValueOnce(lost)
    if (second instanceof Error) call.mockRejectedValueOnce(second)
    else call.mockResolvedValueOnce(second)
    await expect(edit()).rejects.toThrow()
  })
})

it('sends one queued message at once, and says what became of it', async () => {
  call.mockResolvedValue({ sent: 'joined' })
  await expect(realBackend.sendQueued?.('s', 'e')).resolves.toBe('joined')
  expect(call).toHaveBeenCalledWith(
    'harness::send_queued',
    { session_id: 's', entry_id: 'e' },
    expect.anything(),
  )
})

it('says what the turn of a waiting message runs on', async () => {
  const picks = {
    model: 'gpt-6-astra',
    provider: 'openai',
    thinking_level: 'high',
    provider_options: { openai: { reasoning_effort: 'max' } },
  }
  const turn_opts = { model: 'opus', provider: 'acp', thinking_level: 'low' }
  const run = async (more: object) => {
    const message = { role: 'user', content: [{ type: 'text', text: 'hi' }] }
    const row = { entry_id: 'e', message, queued_at: 1, ...more }
    call.mockResolvedValue({ status: 'running', queued: [row] })
    const [read] = (await realBackend.listQueued?.('s')) ?? []
    return [read.model, read.effort, read.follows]
  }
  const own = 'openai::gpt-6-astra'
  expect(await run({ after_turn: true, picks, model_follows: true })).toEqual([
    own,
    'max',
    true,
  ])
  expect(await run({ after_turn: true, picks })).toEqual([
    own,
    'max',
    undefined,
  ])
  expect(await run({ alone: { compact: true }, picks })).toEqual([
    own,
    null,
    undefined,
  ])
  expect(await run({ turn_opts, model_follows: true })).toEqual([
    'acp::opus',
    'low',
    true,
  ])
  // It joins the running turn, also after it was to wait for the end of it.
  const none = [undefined, undefined, undefined]
  expect(await run({ model_follows: true })).toEqual(none)
  expect(await run({ picks, model_follows: true })).toEqual(none)
})

it('puts what was picked since into what waits', async () => {
  call.mockResolvedValue({ changed: 2 })
  const picked = {
    model: 'openai::gpt-6-astra',
    thinkingLevel: 'high',
    speed: 'fast',
    harness: 'iii',
  } as const
  await expect(realBackend.repickQueued?.('s', picked)).resolves.toBe(2)
  expect(call).toHaveBeenCalledWith(
    'harness::repick_queued',
    {
      session_id: 's',
      harness: 'iii',
      provider: 'openai',
      model: 'gpt-6-astra',
      thinking_level: 'high',
      provider_options: { openai: { reasoning_effort: 'high', speed: 'fast' } },
    },
    expect.anything(),
  )
})
