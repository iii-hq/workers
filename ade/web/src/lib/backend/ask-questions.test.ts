import { describe, expect, it, vi } from 'vitest'
import {
  type AskClient,
  askBackend,
  canDismissAsk,
  parseAskEntry,
} from './ask-questions'

const row = (over: Record<string, unknown> = {}) => ({
  session_id: 's',
  question_id: 'q1',
  turn_id: 't1',
  asked_at: 5,
  state: 'open',
  about: { class: 'scope' },
  questions: [
    {
      header: 'Tree',
      question: 'Which tree?',
      multi_select: false,
      options: [
        { label: 'Pear', description: 'April', preview: '**white**' },
        { label: 'Plum', recommended: true },
      ],
    },
  ],
  ...over,
})
const backendWith = (call: ReturnType<typeof vi.fn>) =>
  askBackend(async () => ({ call }) as unknown as AskClient)

describe('a stored question', () => {
  it('is read with its previews, its defaults and what it blocks', () => {
    expect(
      parseAskEntry(
        row({
          deliver_to: 'claude-code',
          keep_working: true,
          takes_files: true,
          waits_on: 'agent',
        }),
      ),
    ).toMatchObject({
      questionId: 'q1',
      phase: 'waiting',
      kind: 'scope',
      deliverTo: 'claude-code',
      keepWorking: true,
      takesFiles: true,
      waitsOnAgent: true,
      questions: [
        {
          freeText: true,
          multiSelect: false,
          options: [
            { label: 'Pear', preview: '**white**', recommended: false },
            { label: 'Plum', recommended: true },
          ],
        },
      ],
    })
  })

  it.each(['permission', 'trust', 'terminal', 'held_message', 'form'])(
    'with a %s object keeps its own card',
    (name) => expect(parseAskEntry(row({ [name]: { v: 2 } }))).toBeNull(),
  )

  it.each([
    ['open', undefined, 'waiting'],
    ['expired', undefined, 'waiting'],
    ['answering', undefined, 'waiting'],
    ['answering', 'answered', 'settling'],
    ['answered', 'answered', 'closed'],
    ['dismissed', 'dismissed', 'closed'],
    ['withdrawn', 'withdrawn', 'closed'],
    ['something new', undefined, 'closed'],
  ])('%s with outcome %s is %s', (state, outcome, phase) => {
    expect(parseAskEntry(row({ state, outcome }))?.phase).toBe(phase)
  })

  it('that cannot be read whole is left to its card', () => {
    expect(parseAskEntry(row({ questions: [] }))).toBeNull()
    expect(
      parseAskEntry(row({ questions: [{ header: 'A', question: 'B?' }] })),
    ).toBeNull()
  })
})

describe('the store', () => {
  it('is read page by page, this session only, the oldest first', async () => {
    const call = vi
      .fn()
      .mockResolvedValueOnce({
        entries: [row({ question_id: 'late', asked_at: 9 })],
        cursor: 'c',
      })
      .mockResolvedValueOnce({
        entries: [row(), row({ session_id: 'other', question_id: 'q0' })],
      })
    const { questions } = await backendWith(call).list('s')
    expect(questions.map((entry) => entry.questionId)).toEqual(['q1', 'late'])
    expect(call.mock.calls[1][1]).toEqual({
      session_id: 's',
      limit: 200,
      cursor: 'c',
    })
  })

  // Prevents: a message typed on that answers a permission request.
  it.each([
    [true, { deliver_to: 'claude-code', permission: { v: 2 } }],
    [true, { deliver_to: 'claude-code', trust: { v: 2 } }],
    [false, { deliver_to: 'claude-code', terminal: { v: 2 } }],
    [false, { deliver_to: 'claude-code' }],
    [false, { deliver_to: 'acp-client', permission: { v: 2 } }],
    [
      false,
      {
        deliver_to: 'claude-code',
        permission: { v: 2 },
        state: 'answered',
        outcome: 'answered',
      },
    ],
  ])(
    'says %s whether a card takes a message as its answer: %j',
    async (takes, over) => {
      const call = vi.fn().mockResolvedValue({ entries: [row(over)] })
      const { cardTakesMessages } = await backendWith(call).list('s')
      expect(cardTakesMessages).toBe(takes)
    },
  )

  it('refuses a reply that is not a list', async () => {
    const call = vi.fn().mockResolvedValue({})
    await expect(backendWith(call).list('s')).rejects.toThrow()
  })
})

describe('closing a question without an answer', () => {
  const close = async (over: Record<string, unknown>) => {
    const call = vi.fn().mockResolvedValue(row({ state: 'dismissed' }))
    const entry = parseAskEntry(row(over))
    if (!entry) throw new Error('not a question')
    await backendWith(call).close('s', entry)
    return call.mock.calls[0].slice(0, 2)
  }

  it('tells nobody when iii’s own agent asked: it is not waiting', async () => {
    expect(await close({})).toEqual([
      'harness::ask::dismiss',
      { session_id: 's', question_id: 'q1', by: { channel: 'chat' } },
    ])
  })

  it('tells a worker’s agent, which would wait for ever', async () => {
    expect(await close({ deliver_to: 'claude-code' })).toEqual([
      'harness::ask::answer',
      {
        session_id: 's',
        question_id: 'q1',
        turn_id: 't1',
        dismissed: true,
        by: { channel: 'chat' },
      },
    ])
  })

  it.each([
    [undefined, 'security', true],
    ['claude-code', 'scope', true],
    ['claude-code', 'routine', true],
    ['claude-code', 'run_health', true],
    ['claude-code', 'security', false],
    ['claude-code', 'publish', false],
  ])('asked through %s about %s: possible is %s', (deliverTo, kind, can) => {
    expect(canDismissAsk({ deliverTo, kind })).toBe(can)
  })
})

it('an answer names the turn that asked', async () => {
  const call = vi.fn().mockResolvedValue(row({ state: 'answered' }))
  const entry = parseAskEntry(row())
  if (!entry) throw new Error('not a question')
  const answers = [{ header: 'Tree', choice: 'Pear' }]
  await backendWith(call).answer('s', entry, answers)
  expect(call.mock.calls[0].slice(0, 2)).toEqual([
    'harness::ask::answer',
    {
      session_id: 's',
      question_id: 'q1',
      turn_id: 't1',
      answers,
      by: { channel: 'chat' },
    },
  ])
})
