import { expect, it } from 'vitest'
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
