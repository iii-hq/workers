import { describe, expect, it, vi } from 'vitest'
import type { SessionSearchHit } from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import { type HeldChats, withUnlistedChats } from './unlisted-chats'

function hit(
  session_id: string,
  extra: Partial<SessionSearchHit> = {},
): SessionSearchHit {
  return {
    session_id,
    title: `title of ${session_id}`,
    updated_at: 7,
    matched_in: 'title',
    title_ranges: [],
    ...extra,
  }
}

const child = (id: string, relation?: 'subagent' | 'side_chat') =>
  hit(id, { relation, parent_session_id: 'above', root_session_id: 'above' })

function reader(metadata: Record<string, Record<string, unknown> | null>) {
  return vi.fn(async (id: string) => {
    const found = metadata[id]
    return found
      ? ({ session_id: id, metadata: found } as unknown as SessionMeta)
      : null
  })
}

const held: HeldChats = {
  shown: new Map([['new', { id: 'new', title: 'Renamed here', updatedAt: 9 }]]),
  ids: new Set(['new', 'held-side']),
}

async function shownIds(
  hits: SessionSearchHit[],
  read: ReturnType<typeof reader>,
) {
  return [...(await withUnlistedChats(hits, held, read)).chats.keys()]
}

describe('withUnlistedChats', () => {
  it('adds an old conversation without reading it', async () => {
    const read = reader({})
    const { chats } = await withUnlistedChats(
      [hit('new'), hit('old', { root_session_id: 'old' })],
      held,
      read,
    )
    expect(chats.get('old')).toEqual({
      id: 'old',
      title: 'title of old',
      updatedAt: 7,
    })
    // The sidebar's own row wins over the server's title.
    expect(chats.get('new')?.title).toBe('Renamed here')
    expect(read).not.toHaveBeenCalled()
  })

  it('keeps a held side chat out', async () => {
    const read = reader({})
    expect(await shownIds([child('held-side', 'side_chat')], read)).toEqual([
      'new',
    ])
    expect(read).not.toHaveBeenCalled()
  })

  it('leaves out an old side chat, and shows one that was kept', async () => {
    const read = reader({
      side: { side_chat_of: 'above' },
      kept: { side_chat_of: 'above', side_chat_keep: true },
    })
    expect(
      await shownIds(
        [child('side', 'side_chat'), child('kept', 'side_chat')],
        read,
      ),
    ).toEqual(['new', 'kept'])
  })

  it('shows an old sub-agent, but not one spawned inside a side chat', async () => {
    const read = reader({
      sub: { parent_session_id: 'above' },
      above: {},
      'side-sub': { parent_session_id: 'side' },
      side: { side_chat_of: 'above' },
      'held-side-sub': { parent_session_id: 'held-side' },
    })
    expect(
      await shownIds(
        [
          child('sub', 'subagent'),
          child('side-sub', 'subagent'),
          child('held-side-sub', 'subagent'),
        ],
        read,
      ),
    ).toEqual(['new', 'sub'])
  })

  it('reads a hit from a session-manager that does not name its root', async () => {
    const read = reader({ plain: {}, side: { side_chat_of: 'above' } })
    expect(await shownIds([hit('plain'), hit('side')], read)).toEqual([
      'new',
      'plain',
    ])
  })

  it('leaves out a hit that is gone, and counts one that cannot be read', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const read = vi.fn(async (id: string) => {
      if (id === 'broken') throw new Error('offline')
      return null
    })
    const { chats, unread } = await withUnlistedChats(
      [
        child('broken', 'subagent'),
        child('gone', 'subagent'),
        hit('old', { root_session_id: 'old' }),
      ],
      held,
      read,
    )
    expect([...chats.keys()]).toEqual(['new', 'old'])
    expect(unread).toBe(1)
    expect(warn.mock.calls.map(([text]) => text)).toEqual([
      '[palette] could not read broken',
    ])
    warn.mockRestore()
  })

  it('does not hold the other rows back for a read that hangs', async () => {
    vi.useFakeTimers()
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const read = vi.fn(
        (_: string) => new Promise<SessionMeta | null>(() => {}),
      )
      const found = withUnlistedChats(
        [child('slow', 'subagent'), hit('old', { root_session_id: 'old' })],
        held,
        read,
      )
      await vi.advanceTimersByTimeAsync(2_000)
      const { chats, unread } = await found
      expect([...chats.keys()]).toEqual(['new', 'old'])
      expect(unread).toBe(1)
      expect(warn).toHaveBeenCalledTimes(1)
    } finally {
      warn.mockRestore()
      vi.useRealTimers()
    }
  })

  it('ends on parents that point at each other', async () => {
    const read = reader({
      a: { parent_session_id: 'b' },
      b: { parent_session_id: 'a' },
    })
    expect(await shownIds([child('a', 'subagent')], read)).toEqual(['new', 'a'])
  })

  it('reads a parent two hits share once', async () => {
    const read = reader({
      a: { parent_session_id: 'above' },
      b: { parent_session_id: 'above' },
      above: {},
    })
    await shownIds([child('a', 'subagent'), child('b', 'subagent')], read)
    expect(read.mock.calls.map(([id]) => id).sort()).toEqual([
      'a',
      'above',
      'b',
    ])
  })
})
