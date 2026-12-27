import { describe, expect, it } from 'vitest'
import type { Message, SystemMessage, UserMessage } from '@/types/chat'
import contract from '../../../../harness/contracts/entry-ids.json'
import { createModelTroubles, type TroubleNow } from './model-trouble'

const IDLE: TroubleNow = { working: false, carriesOnAt: null }
const DOWN = 'router/provider_unavailable'
const LIMIT = 'llm.usage_limit'

const failure = (at: number, code = DOWN, provider = 'openai') =>
  ({
    id: `f${at}`,
    role: 'system',
    kind: 'turn-failure',
    content: 'It failed.',
    technicalDetails: { code, provider },
    ...(code === LIMIT
      ? {
          failure: {
            usageLimit: { window: null, resetsAtMs: null, account: null },
          },
        }
      : {}),
    createdAt: at,
  }) satisfies SystemMessage
const attempt = (
  at: number,
  status: 'recovering' | 'recovered' = 'recovering',
) =>
  ({
    id: `r${at}`,
    role: 'system',
    kind: 'notice',
    content: 'Retrying',
    recovery: { status },
    ...(status === 'recovering'
      ? { technicalDetails: { code: DOWN, provider: 'openai' } }
      : {}),
    createdAt: at,
  }) satisfies SystemMessage
const prompt = (at: number, more: Partial<UserMessage> = {}): Message => ({
  id: `u${at}`,
  role: 'user',
  content: 'go',
  createdAt: at,
  ...more,
})
const answer = (at: number, stopReason: 'end' | 'error' = 'end'): Message => ({
  id: `a${at}`,
  role: 'assistant',
  content: 'Half or whole',
  stopReason,
  createdAt: at,
})

/** Ids of the rows, and what each spell says. */
function rows(messages: Message[], now: Partial<TroubleNow> = {}) {
  return createModelTroubles()(messages, { ...IDLE, ...now }).map((message) => {
    const trouble = message.role === 'system' ? message.trouble : undefined
    if (!trouble) return message.id
    const { state, events, since, until } = trouble
    return {
      id: message.id,
      state,
      events: events.length,
      since,
      until,
    }
  })
}

describe('a spell of trouble around the model', () => {
  it('is one row however often it was tried', () => {
    expect(
      rows([
        prompt(1),
        attempt(2),
        answer(3, 'error'),
        attempt(4),
        failure(5),
        prompt(6, { notification: true }),
        failure(7),
      ]),
    ).toEqual([
      'u1',
      'a3',
      'u6',
      {
        id: 'r2',
        state: 'needs-you',
        events: 4,
        since: 2,
        until: null,
      },
    ])
  })

  it('is over once an answer got through, and says when', () => {
    expect(
      rows([prompt(1), attempt(2), attempt(3, 'recovered'), answer(4)]),
    ).toEqual([
      'u1',
      { id: 'r2', state: 'over', events: 1, since: 2, until: 3 },
      'a4',
    ])
    expect(rows([failure(2), answer(9)])[0]).toMatchObject({
      state: 'over',
      until: 9,
    })
  })

  it('holds while iii tries again or the chat waits for its limit', () => {
    expect(rows([failure(2)], { working: true })[0]).toMatchObject({
      state: 'holding',
    })
    const [row] = createModelTroubles()([failure(2, LIMIT)], {
      working: false,
      carriesOnAt: 99,
    })
    expect(row).toMatchObject({
      trouble: { state: 'holding', carriesOnAt: 99 },
    })
  })

  it('begins anew after the person wrote, but not after a schedule did', () => {
    const chat = [failure(1), prompt(2), failure(3)]
    expect(rows(chat)).toMatchObject([
      { id: 'f1', state: 'over', until: null },
      'u2',
      { id: 'f3', state: 'needs-you' },
    ])
    expect(rows(chat, { scheduled: true })).toMatchObject([
      'u2',
      { id: 'f1', events: 2 },
    ])
    // What the person types in there is theirs all the same.
    const typed = [failure(1), prompt(2, { id: 'e_idem_msg-1' }), failure(3)]
    expect(rows(typed, { scheduled: true })).toHaveLength(3)
  })

  it('is over when the person stopped the turn, or the reply is a picture', () => {
    const stop: Message = {
      id: 'e_t1_stopped',
      role: 'system',
      content: 'Stopped',
      createdAt: 3,
    }
    expect(rows([attempt(2), stop])[0]).toMatchObject({ state: 'over' })
    // Prevents: Stop that makes a sign-in look renewed.
    const signedOut = failure(1, 'router/provider_auth_expired')
    expect(rows([signedOut, attempt(2), stop])).toMatchObject([
      { id: 'f1', state: 'needs-you' },
      { id: 'r2', state: 'over' },
      'e_t1_stopped',
    ])
    const picture = { ...answer(3), content: '', pictures: [{ url: 'x' }] }
    expect(rows([failure(2), picture as unknown as Message])[0]).toMatchObject({
      state: 'over',
      until: 3,
    })
  })

  it('tells a stop from every other notice, as the workers write their ids', () => {
    const under = (id: string) => {
      const notice: Message = { id, role: 'system', content: '', createdAt: 3 }
      return rows([failure(2), notice])[0]
    }
    for (const { entry_id } of contract.stopped) {
      expect(under(entry_id), entry_id).toMatchObject({ state: 'over' })
    }
    for (const { entry_id } of [...contract.sent, ...contract.neither]) {
      expect(under(entry_id), entry_id).toMatchObject({ state: 'needs-you' })
    }
  })

  // Prevents: a sign-in nobody renewed that looks settled, because the next
  // turn failed on something else.
  it('leaves what somebody has to put right until it is', () => {
    const signedOut = failure(1, 'router/provider_auth_expired')
    const down = failure(3)
    expect(rows([signedOut, down])).toMatchObject([
      { id: 'f1', state: 'needs-you' },
      { id: 'f3', state: 'needs-you' },
    ])
    expect(rows([signedOut, down], { working: true })).toMatchObject([
      { id: 'f1', state: 'needs-you' },
      { id: 'f3', state: 'holding' },
    ])
    // A provider that was away needs nobody.
    expect(rows([down, failure(4, LIMIT)])).toMatchObject([
      { id: 'f3', state: 'over', until: 4 },
      { id: 'f4', state: 'needs-you' },
    ])
    // It was back by the time of the next failure, not of the answer.
    expect(rows([down, failure(4, LIMIT), answer(9)])[0]).toMatchObject({
      until: 4,
    })
    expect(rows([signedOut, down, answer(5)])).toMatchObject([
      { id: 'f1', state: 'over', until: 5 },
      { id: 'f3', state: 'over', until: 5 },
      'a5',
    ])
  })

  it('joins a try that names no provider with the failure that does', () => {
    const nameless = { ...attempt(1), technicalDetails: { code: DOWN } }
    expect(rows([nameless, failure(2)])).toMatchObject([
      { id: 'r1', events: 2 },
    ])
  })

  it('keeps the limits of two accounts apart, and the one the chat left is over', () => {
    const limit = (at: number, account: string) => ({
      ...failure(at, LIMIT),
      failure: { usageLimit: { window: null, resetsAtMs: null, account } },
    })
    expect(rows([limit(1, 'work'), limit(2, 'home')])).toMatchObject([
      { state: 'over' },
      { state: 'needs-you' },
    ])
    expect(rows([limit(1, 'work'), limit(2, 'work')])).toHaveLength(1)
  })

  it('keeps two different things that went wrong apart', () => {
    expect(
      rows([failure(1), failure(2, LIMIT), failure(3, LIMIT, 'other')]),
    ).toHaveLength(3)
  })

  // Prevents: a row for each try while a provider is busy and down by turns.
  it('is still one row each when two things go wrong by turns', () => {
    const signedOut = failure(2, 'router/provider_auth_expired')
    expect(rows([failure(1), signedOut, failure(3)])).toMatchObject([
      { id: 'f2', events: 1 },
      { id: 'f1', events: 2 },
    ])
  })

  // Prevents: an open row closing when the next failure comes in.
  it('keeps its id while it grows', () => {
    const troubles = createModelTroubles()
    expect(troubles([failure(1)], IDLE)[0].id).toBe('f1')
    expect(troubles([failure(1), failure(2)], IDLE)[0].id).toBe('f1')
  })

  it('leaves a send that never left the page alone', () => {
    const unsent = failure(1, 'console.send_failed')
    const messages = [prompt(0), unsent]
    expect(createModelTroubles()(messages, IDLE)).toBe(messages)
  })

  // Prevents: every row drawn again with each word of a reply.
  it('hands back the same row until something about it changes', () => {
    const troubles = createModelTroubles()
    const failed = failure(1)
    const first = troubles([failed, answer(2)], IDLE)[0]
    expect(troubles([failed, answer(2), prompt(3)], IDLE)[0]).toBe(first)
    expect(troubles([failed], IDLE)[0]).not.toBe(first)
  })
})
