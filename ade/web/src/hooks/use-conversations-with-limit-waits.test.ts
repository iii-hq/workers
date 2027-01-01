import { expect, it } from 'vitest'
import { asleepChats } from '@/lib/chat-snooze'
import type { Conversation } from '@/types/chat'
import { withLimitWaits } from './use-conversations-with-limit-waits'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

it('joins the waits on, drops those that ended, and keeps untouched rows', () => {
  const list = [chat('plain'), chat('over', { carriesOn: { untilMs: 1 } })]
  const untouched = [chat('plain')]
  expect(withLimitWaits(untouched, new Map())).toBe(untouched)

  const waits = new Map([['waits', { untilMs: 7, reason: 'limit' as const }]])
  const all = [...list, chat('waits')]
  const out = withLimitWaits(all, waits)
  expect(out[0]).toBe(list[0])
  expect(out[1]).not.toHaveProperty('carriesOn')
  expect(out[2].carriesOn).toEqual({ untilMs: 7, reason: 'limit' })
  // Another chat changed: these are the same objects still.
  expect(withLimitWaits([...all], waits)[2]).toBe(out[2])
})

it('keeps a snoozed failure asleep until its own record is settled', () => {
  const chats = [
    chat('a', {
      status: 'error',
      statusSince: { status: 'error', since: 2, at: 2, reasonSince: 2 },
      statusFailure: { code: 'llm.usage_limit' },
      snoozed: { at: 1 },
    }),
  ]
  const pending = withLimitWaits(
    chats,
    new Map(),
    undefined,
    new Map([['a', 'pending']]),
  )
  expect(asleepChats(pending, 3).has('a')).toBe(true)
  const stale = new Map([['a', { untilMs: 7, reason: 'limit' as const }]])
  const failed = withLimitWaits(
    chats,
    stale,
    new Set(['a']),
    new Map([['a', 'failed']]),
  )
  expect(asleepChats(failed, 3).has('a')).toBe(false)
})
