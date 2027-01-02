import { describe, expect, it } from 'vitest'
import { contextItemCount, parseContextItems } from './context-items'

const wire = {
  session_id: 's1',
  message_count: 12,
  generated_at_ms: 5,
  subagents: [
    {
      session_id: 'c1',
      title: 'Find senders',
      status: 'done',
      display: 'Explore',
      started_at_ms: 1,
      descendants: 0,
    },
    { title: 'no id' },
  ],
  pull_requests: [
    {
      repo: 'acme/web',
      number: 482,
      url: 'https://github.com/acme/web/pull/482',
      state: 'open',
      checks: 'passing',
      entry_id: 'e1',
      source: 'created',
    },
    {
      repo: 'acme/web',
      number: 479,
      url: 'https://github.com/acme/web/pull/479',
      state: 'weird',
      entry_id: 'e2',
      source: 'mentioned',
    },
  ],
  links: [{ url: 'https://docs.example.com/x', entry_id: 'e3', count: 2 }],
  attachments: [
    {
      name: 'log.txt',
      mime: 'text/plain',
      size: 48,
      direction: 'sent',
      entry_id: 'e4',
    },
  ],
  images: [
    { mime: 'image/png', direction: 'sent', entry_id: 'e5', block_index: 0 },
    {
      attachment_id: 'a1',
      mime: 'image/png',
      direction: 'received',
      entry_id: 'e6',
      block_index: 1,
    },
  ],
  side_chats: [],
  truncated: { links: true },
}

describe('harness::context-items parsing (§1.2.4)', () => {
  it('keeps the known fields and drops rows without ids', () => {
    const items = parseContextItems(wire)
    expect(items.subagents).toHaveLength(1)
    expect(items.subagents[0]).toMatchObject({
      display: 'Explore',
      status: 'done',
    })
    expect(items.pull_requests[0]).toMatchObject({
      state: 'open',
      checks: 'passing',
      source: 'created',
    })
    // An unknown state is left out, not guessed.
    expect(items.pull_requests[1].state).toBeUndefined()
    // A link without a host gets the URL's.
    expect(items.links[0].host).toBe('docs.example.com')
    expect(items.images.map((i) => i.direction)).toEqual(['sent', 'received'])
    expect(items.truncated).toEqual({ links: true })
  })

  it('counts every listed item for the badge, less dismissed pull requests', () => {
    const items = parseContextItems(wire)
    expect(contextItemCount(items, 3)).toBe(3 + 2 + 1 + 1 + 2)
    expect(contextItemCount(items, 3, new Set(['acme/web#479']))).toBe(8)
  })

  it("keeps the sub-agent a fetched link's entry belongs to (W3.4)", () => {
    const items = parseContextItems({
      links: [
        {
          url: 'https://nodejs.org/en/about/previous-releases',
          host: 'nodejs.org',
          source: 'fetched',
          session_id: 's_child',
          entry_id: 'e_t_ebf9_toolu_f866',
          count: 1,
        },
        { url: 'https://docs.example.com/x', entry_id: 'e3', count: 2 },
      ],
    })
    expect(items.links[0].session_id).toBe('s_child')
    expect(items.links[1]).not.toHaveProperty('session_id')
  })

  it('reads questions at both depths and accepts an older harness', () => {
    const items = parseContextItems({
      subagents: [{ session_id: 'a', awaiting_answer: true }],
      nested_subagents: [
        {
          session_id: 'b',
          parent_session_id: 'a',
          awaiting_answer: true,
          status: 'done',
        },
        {
          session_id: 'c',
          parent_session_id: 'a',
          awaiting_answer: 'false',
          phase: 'waiting',
        },
        { session_id: 'orphan' },
        { parent_session_id: 'a' },
      ],
    })
    expect(items.subagents[0]?.awaiting_answer).toBe(true)
    expect(items.nested_subagents).toMatchObject([
      {
        session_id: 'b',
        parent_session_id: 'a',
        awaiting_answer: true,
        status: 'done',
      },
      { session_id: 'c', awaiting_answer: false, phase: 'waiting' },
    ])
    expect(parseContextItems(wire).nested_subagents).toEqual([])
    expect(parseContextItems(wire).subagents[0]?.awaiting_answer).toBe(false)
  })

  it('reads the last turns, and none from an older harness', () => {
    const { subagent_turns } = parseContextItems({
      subagent_turns: [
        { session_id: 'a', started_at_ms: 5, ended_at_ms: 9 },
        { session_id: 'b', started_at_ms: 6 },
        { session_id: 'c' },
      ],
    })
    expect(subagent_turns).toEqual([
      { session_id: 'a', started_at_ms: 5, ended_at_ms: 9 },
      { session_id: 'b', started_at_ms: 6, ended_at_ms: undefined },
    ])
    expect(parseContextItems(wire).subagent_turns).toEqual([])
  })

  it('survives an empty or malformed answer', () => {
    expect(parseContextItems(null)).toMatchObject({ links: [], images: [] })
  })
})
