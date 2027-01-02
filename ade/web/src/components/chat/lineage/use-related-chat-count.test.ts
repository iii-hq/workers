import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import { lineageThreads } from './lineage-threads'
import { subagentTick } from './use-related-chat-count'

const chat = (id: string, extra: Partial<Conversation>): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  status: 'working',
  serverStatusUpdatedAt: 1,
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

describe('subagentTick', () => {
  const tick = (nested: Partial<Conversation>, other = 1) =>
    subagentTick(
      [
        chat('a', { parentId: 'main' }),
        chat('nested', { parentId: 'a', ...nested }),
        chat('stranger', { updatedAt: other }),
      ],
      'main',
    )

  it('changes when a nested agent begins or ends a turn', () => {
    const before = tick({})
    expect(tick({ status: 'done' })).not.toBe(before)
    expect(tick({ title: 'renamed', messages: [] }, 9)).toBe(before)
  })

  it('stays as it is through the phases of a turn', () => {
    const phase = (statusReason: string, serverStatusUpdatedAt: number) =>
      tick({ statusReason, serverStatusUpdatedAt })
    const before = phase('preparing context', 1)
    expect(phase('waiting for gpt-6.3-astra', 2)).toBe(before)
    expect(phase('running tools', 3)).toBe(before)
  })

  it('asks for a turn that began unseen when that one ends', () => {
    // Done and at work again between two looks: nothing to see yet.
    const read = tick({ serverStatusUpdatedAt: 1 })
    expect(tick({ serverStatusUpdatedAt: 5 })).toBe(read)
    const ended = { status: 'done', serverStatusUpdatedAt: 9 } as const
    expect(tick(ended)).not.toBe(read)
    // The turn read then is the last one, whatever was read before.
    const [, agent] = lineageThreads({
      conversation: chat('main', {}),
      conversations: [chat('a', { parentId: 'main', ...ended })],
      connectionState: 'connected',
      turns: [{ session_id: 'a', started_at_ms: 5, ended_at_ms: 9 }],
    })
    expect(agent).toMatchObject({ startedAt: 5, completedAt: 9 })
  })
})
