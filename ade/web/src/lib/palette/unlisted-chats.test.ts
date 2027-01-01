import { describe, expect, it, vi } from 'vitest'
import type { SessionSearchHit } from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import { keptReads } from './kept-reads'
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
  const { chats } = await withUnlistedChats(hits, held, keptReads(read))
  return [...chats.keys()]
}

describe('withUnlistedChats', () => {
  it('adds an old conversation without reading it', async () => {
    const read = reader({})
    const { chats } = await withUnlistedChats(
      [hit('new'), hit('old', { root_session_id: 'old' })],
      held,
      keptReads(read),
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
      keptReads(read),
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
        keptReads(read),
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

  it('leaves out and counts a hit with more parents than it reads', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    // p0 has none above it, p9 has nine.
    const chain = Object.fromEntries(
      Array.from({ length: 10 }, (_, at) => [
        `p${at}`,
        at === 0 ? {} : { parent_session_id: `p${at - 1}` },
      ]),
    )
    const { chats, unread } = await withUnlistedChats(
      [child('p8', 'subagent'), child('p9', 'subagent')],
      held,
      keptReads(reader(chain)),
    )
    expect([...chats.keys()]).toEqual(['new', 'p8'])
    expect(unread).toBe(1)
    warn.mockRestore()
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

  it('gives the rows that need no read before it reads', async () => {
    const read = vi.fn((_: string) => new Promise<SessionMeta | null>(() => {}))
    const onKnown = vi.fn()
    void withUnlistedChats(
      [
        child('slow', 'subagent'),
        hit('new'),
        hit('old', { root_session_id: 'old' }),
      ],
      held,
      keptReads(read),
      { onKnown, signal: AbortSignal.abort() },
    )
    expect(onKnown).toHaveBeenCalledTimes(1)
    expect([...onKnown.mock.calls[0][0].keys()]).toEqual(['new', 'old'])
    expect(read).not.toHaveBeenCalled()
  })

  // A hundred sub-agents, each with a parent of its own, typed past meanwhile.
  it('reads a few at a time, and none for a query that was typed past', async () => {
    const answers: Array<() => void> = []
    const read = vi.fn(
      (id: string) =>
        new Promise<SessionMeta | null>((resolve) => {
          const metadata = id.startsWith('sub')
            ? { parent_session_id: `above-${id}` }
            : {}
          answers.push(() =>
            resolve({ session_id: id, metadata } as unknown as SessionMeta),
          )
        }),
    )
    const settle = () => new Promise((resolve) => setTimeout(resolve))
    const hits = Array.from({ length: 100 }, (_, at) =>
      child(`sub-${at}`, 'subagent'),
    )
    const reads = keptReads(read)
    const typed = new AbortController()
    const past = withUnlistedChats(hits, held, reads, { signal: typed.signal })
    await settle()
    expect(read).toHaveBeenCalledTimes(8)
    typed.abort()
    for (const answer of answers.splice(0)) answer()
    expect([...(await past).chats.keys()]).toEqual(['new'])
    expect(read).toHaveBeenCalledTimes(8)

    // The next query goes on from what was read, and gets through to the end.
    const next = withUnlistedChats(hits, held, reads)
    let most = 0
    let done = false
    void next.then(() => {
      done = true
    })
    while (!done) {
      await settle()
      most = Math.max(most, answers.length)
      for (const answer of answers.splice(0)) answer()
    }
    expect((await next).chats.size).toBe(101)
    expect(most).toBeLessThanOrEqual(8)
    const ids = read.mock.calls.map(([id]) => id)
    expect(ids).toHaveLength(200)
    expect(new Set(ids).size).toBe(200)
  })

  it('gives every chat its turn, however slow, but one that hangs', async () => {
    vi.useFakeTimers()
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      // Eleven rounds of half a second, and one read that never answers.
      const read = vi.fn(
        (id: string) =>
          new Promise<SessionMeta | null>((resolve) => {
            if (id === 'sub-3') return
            const meta = { session_id: id, metadata: {} }
            setTimeout(() => resolve(meta as unknown as SessionMeta), 500)
          }),
      )
      const hits = Array.from({ length: 80 }, (_, at) =>
        child(`sub-${at}`, 'subagent'),
      )
      const found = withUnlistedChats(hits, held, keptReads(read))
      await vi.advanceTimersByTimeAsync(10_000)
      const { chats, unread } = await found
      expect(chats.size).toBe(80)
      expect(unread).toBe(1)
    } finally {
      warn.mockRestore()
      vi.useRealTimers()
    }
  })

  it('tries a read that failed again with the next query', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const read = reader({ sub: {} })
    read.mockRejectedValueOnce(new Error('offline'))
    const reads = keptReads(read)
    const hits = [child('sub', 'subagent')]
    expect((await withUnlistedChats(hits, held, reads)).unread).toBe(1)
    expect((await withUnlistedChats(hits, held, reads)).unread).toBe(0)
    warn.mockRestore()
  })
})
