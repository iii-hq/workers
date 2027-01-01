/**
 * The cases are from T3 Code (packages/client-runtime/src/state/
 * threadSnoozed.test.ts at 72387102edd), adapted.
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 */
import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import {
  approvalHolds,
  asksAfter,
  asleepChats,
  endWakes,
  snoozeBefore,
  snoozeIn,
  wokeAt,
} from './chat-snooze'

const AT = 100
const NOW = 200
const LATER = 300
const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})
const snoozed = { at: AT, until: LATER }
const asleep = (...chats: Conversation[]) => [...asleepChats(chats, NOW).keys()]

describe('reading a snooze', () => {
  it('takes one with a time and one without, and nothing else', () => {
    expect(snoozeIn({ snoozed: { at: 1, until: 2 } })).toEqual({
      at: 1,
      until: 2,
    })
    expect(snoozeIn({ snoozed: { at: 1 } })).toEqual({ at: 1 })
    for (const value of [null, true, 5, { until: 2 }, { at: 1, until: 'x' }])
      expect(snoozeIn({ snoozed: value })).toBeUndefined()
    expect(snoozeIn(undefined)).toBeUndefined()
  })
})

describe('who is asleep', () => {
  it('is a chat until its time, and one without a time for good', () => {
    const chats = [
      chat('timed', { snoozed }),
      chat('for good', { snoozed: { at: AT } }),
      chat('due', { snoozed: { at: AT, until: NOW } }),
      chat('plain'),
    ]
    expect(asleep(...chats)).toEqual(['timed', 'for good'])
  })

  it('is not one that waits for an approval', () => {
    expect(asleep(chat('a', { snoozed, needsYou: 'approval' }))).toEqual([])
  })

  it('is one whose question was open before, not one that asks since', () => {
    const asks = (needsYouSince?: number) =>
      asleep(chat('a', { snoozed, needsYou: 'question', needsYouSince }))
    expect(asks(AT - 1)).toEqual(['a'])
    expect(asks(AT + 1)).toEqual([])
    // It can't be dated: better shown than hidden.
    expect(asks(undefined)).toEqual([])
  })

  it('is not one that ended on a question since, whoever lists it', () => {
    const asks = (serverStatusUpdatedAt?: number, more: object = {}) =>
      asleep(
        chat('a', {
          snoozed,
          status: 'done',
          statusReason: 'awaiting answer',
          serverStatusUpdatedAt,
          ...more,
        }),
      )
    expect(asks(AT + 1)).toEqual([])
    expect(asks(undefined)).toEqual([])
    // Open before, so put off with it; the list's own date is the better one.
    expect(asks(AT - 1)).toEqual(['a'])
    expect(
      asks(AT + 1, { needsYou: 'question', needsYouSince: AT - 1 }),
    ).toEqual(['a'])
  })

  it('is not one whose sub-agent or side chat asks, however deep', () => {
    const main = chat('a', { snoozed })
    const sub = chat('sub', { parentId: 'a' })
    const deeper = chat('deeper', { parentId: 'sub', needsYou: 'approval' })
    expect(asleep(main, sub, deeper)).toEqual([])
    const side = chat('side', {
      sessionMetadata: { side_chat_of: 'a' },
      needsYou: 'approval',
    })
    expect(asleep(main, side)).toEqual([])
  })

  it('is not one whose sub-agent asks, although the list ends before it', () => {
    const asks = (asksBelow: number) =>
      asleep(chat('a', { snoozed, asksBelow }))
    expect(asks(Infinity)).toEqual([])
    expect(asks(AT + 1)).toEqual([])
    // Open before, so put off with it.
    expect(asks(AT - 1)).toEqual(['a'])
  })

  it('is one that works or is done, not one that failed since', () => {
    const failed = (at: number) =>
      asleep(
        chat('a', {
          snoozed,
          status: 'error',
          statusSince: { status: 'error', since: 1, at, reasonSince: 1 },
          // A rename or a read of the list moves this one.
          serverStatusUpdatedAt: AT + 50,
        }),
      )
    expect(asleep(chat('a', { snoozed, status: 'working' }))).toEqual(['a'])
    expect(asleep(chat('a', { snoozed, status: 'done' }))).toEqual(['a'])
    expect(failed(AT - 1)).toEqual(['a'])
    expect(failed(AT + 1)).toEqual([])
    // At a limit it goes on after by itself nothing failed.
    const waits = { status: 'error', carriesOn: { untilMs: LATER } } as const
    const heard = AT + 1
    const waiting = chat('a', {
      snoozed,
      ...waits,
      statusSince: { status: 'error', since: 1, at: heard, reasonSince: 1 },
    })
    expect(asleep(waiting)).toEqual(['a'])
  })
})

it('an open approval holds its chat and the ones above, a question none', () => {
  const chats = [
    chat('main'),
    chat('sub', { parentId: 'main', needsYou: 'approval' }),
    chat('asks', { needsYou: 'question' }),
  ]
  expect([...approvalHolds(chats)].sort()).toEqual(['main', 'sub'])
  // Of a sub-agent further down than the list reads.
  expect([
    ...approvalHolds([
      chat('far', { asksBelow: Infinity }),
      chat('asked', { asksBelow: 5 }),
    ]),
  ]).toEqual(['far'])
})

it('knows what came for a chat after a moment, below it too', () => {
  const after = (extra: Partial<Conversation>, below?: Partial<Conversation>) =>
    asksAfter(
      [
        chat('a', extra),
        ...(below ? [chat('sub', { parentId: 'a', ...below })] : []),
        chat('other', { needsYou: 'approval' }),
      ],
      'a',
      AT,
    )
  expect(after({})).toBe(false)
  expect(after({ needsYou: 'approval' })).toBe(true)
  expect(after({ needsYou: 'question', needsYouSince: AT - 1 })).toBe(false)
  expect(after({}, { needsYou: 'question', needsYouSince: AT + 1 })).toBe(true)
  const failed = { status: 'error', since: 1, reasonSince: 1 } as const
  expect(
    after({ status: 'error', statusSince: { ...failed, at: AT + 1 } }),
  ).toBe(true)
})

it('a turn that failed or asks wakes its chat, one that is done does not', () => {
  expect(endWakes({ status: 'error' })).toBe(true)
  expect(endWakes({ status: 'done', statusReason: 'awaiting answer' })).toBe(
    true,
  )
  expect(endWakes({ status: 'done' })).toBe(false)
  // At a limit it goes on after, where chats do.
  const limited = {
    status: 'error',
    statusFailure: { code: 'llm.usage_limit' },
  } as const
  expect(endWakes(limited, true)).toBe(false)
  expect(endWakes(limited, false)).toBe(true)
  expect(endWakes({ status: 'error' }, true)).toBe(true)
})

it('an undo brings back the earlier time, and none that has passed', () => {
  expect(snoozeBefore(snoozed, NOW)).toEqual({ until: LATER })
  expect(snoozeBefore({ at: AT }, NOW)).toEqual({})
  expect(snoozeBefore(snoozed, LATER)).toBeNull()
  expect(snoozeBefore(undefined, NOW)).toBeNull()
})

it('a chat woke by itself once its time came', () => {
  expect(wokeAt({ snoozed }, LATER)).toBe(LATER)
  expect(wokeAt({ snoozed }, NOW)).toBeUndefined()
  expect(wokeAt({ snoozed: { at: AT } }, NOW)).toBeUndefined()
  expect(wokeAt({}, NOW)).toBeUndefined()
})
