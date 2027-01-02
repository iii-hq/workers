// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { parseContextItems } from '@/lib/backend/context-items'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { mentionDeleted } from '@/lib/mentions/views'
import type { Conversation } from '@/types/chat'
import { headerSummary, helperSummary } from './helper-summary'
import type { EngineSubagent } from './lineage-threads'
import { deriveLineage } from './lineage-tree'
import { ThreadRelationshipsPanel } from './ThreadRelationshipsControl'
import { useRelatedChatCount } from './use-related-chat-count'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: () => new Promise(() => {}) }),
}))
vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  status: 'working',
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})
const agent = (session_id: string, descendants: number): EngineSubagent => ({
  session_id,
  title: session_id,
  status: 'running',
  started_at_ms: 1,
  descendants,
})
const main = chat('main')

let end = () => {}
function draw(element: React.ReactNode): HTMLElement {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  act(() => root.render(<TooltipProvider>{element}</TooltipProvider>))
  end = () => {
    act(() => root.unmount())
    host.remove()
  }
  return host
}
afterEach(() => end())

describe('agents under an agent that this tab has not loaded', () => {
  const lineage = (conversations: Conversation[], agents: EngineSubagent[]) =>
    deriveLineage({
      conversation: main,
      conversations,
      connectionState: 'connected',
      engineSubagents: agents,
    })

  it('opens an unseen question under its parent and clears it after an answer', () => {
    const items = (asking: boolean) =>
      parseContextItems({
        subagents: [{ ...agent('parent', 2), status: 'done' }],
        nested_subagents: [
          {
            ...agent('child', 0),
            status: 'done',
            parent_session_id: 'parent',
            awaiting_answer: asking,
          },
        ],
      })
    const family = (asking: boolean) =>
      deriveLineage({
        conversation: main,
        conversations: [],
        connectionState: 'connected',
        engineSubagents: items(asking).subagents,
        nestedSubagents: items(asking).nested_subagents,
      })
    const waiting = family(true)
    expect(waiting.total).toBe(3)
    expect(headerSummary(waiting)).toEqual({
      needYou: 1,
      running: 0,
      waiting: 0,
      done: 1,
    })
    expect(helperSummary(waiting)).toBe(
      '3 helpers: 1 needs you, 1 done, 1 not loaded',
    )
    const open = vi.fn()
    const host = draw(
      <ThreadRelationshipsPanel lineage={waiting} onOpenConversation={open} />,
    )
    const row = host.querySelector<HTMLButtonElement>(
      '[data-lineage-row="child"] button',
    )
    expect(row?.textContent).toContain('Needs you')
    act(() => row?.click())
    expect(open).toHaveBeenCalledWith('child')
    expect(headerSummary(family(false))).toEqual({
      needYou: 0,
      running: 0,
      waiting: 0,
      done: 2,
    })
  })

  it('are counted, and named under the one they belong to', () => {
    const under = chat('under', { parentId: 'held' })
    const family = lineage(
      [chat('held', { parentId: 'main' }), under],
      [agent('held', 3), agent('far', 1), agent('alone', 0)],
    )
    // held, far, alone and the one under held; then two of held's, one of far's.
    expect(family.total).toBe(4 + 2 + 1)
    const host = draw(
      <ThreadRelationshipsPanel
        lineage={family}
        onOpenConversation={vi.fn()}
      />,
    )
    expect(
      [...host.querySelectorAll('[data-lineage-unloaded]')].map((note) => [
        note.getAttribute('data-lineage-unloaded'),
        note.textContent,
      ]),
    ).toEqual([
      ['far', '1 more agent under it. Open it to see it.'],
      ['held', '2 more agents under it. Open it to see them.'],
    ])
  })

  it('belong to the one that started them, not to a fork of it', () => {
    const a = chat('a', { parentId: 'main' })
    const n = chat('n', { parentId: 'a' })
    const missing = (chats: Conversation[], agents: EngineSubagent[]) => {
      const { total, unloaded } = lineage(chats, agents)
      return { total, unloaded: Object.fromEntries(unloaded) }
    }
    // A fork keeps the link of its source, and the engine counts by that.
    const nf = chat('nf', { parentId: 'a', forkedFrom: 'n' })
    expect(missing([a, n, nf], [agent('a', 2)])).toEqual({
      total: 3,
      unloaded: {},
    })
    const af = chat('af', { parentId: 'main', forkedFrom: 'a' })
    expect(missing([a, af], [agent('a', 0), agent('af', 2)])).toEqual({
      total: 4,
      unloaded: { af: 2 },
    })
    const c = chat('c', { parentId: 'af' })
    expect(missing([a, af, c], [agent('a', 1), agent('af', 1)])).toEqual({
      total: 4,
      unloaded: { a: 1 },
    })
  })

  it('are not offered under one that was deleted', () => {
    const host = draw(
      <ThreadRelationshipsPanel
        lineage={lineage([], [agent('far', 2)])}
        onOpenConversation={vi.fn()}
      />,
    )
    const note = () => host.querySelector('[data-lineage-unloaded="far"]')
    expect(note()).toBeTruthy()
    act(() => {
      publishLiveMentionViews(
        'session',
        chatMentionViews([{ id: 'far', title: 'far' }]),
      )
      mentionDeleted('session', 'far')
      publishLiveMentionViews('session', new Map())
    })
    expect(note()).toBeNull()
  })

  it('are none when the engine knows of no more, or says nothing', () => {
    const held = chat('held', { parentId: 'main' })
    const under = chat('under', { parentId: 'held' })
    expect(lineage([held, under], [agent('held', 1)]).total).toBe(2)
    // One it has not counted yet, or an older engine.
    expect(lineage([held, under], [agent('held', 0)]).total).toBe(2)
    const { descendants: _none, ...older } = agent('held', 0)
    expect(lineage([held, under], [older]).total).toBe(2)
  })
})

describe('the count on the tab', () => {
  it('counts a loaded grandchild and its engine rows just once', () => {
    const items = parseContextItems({
      subagents: [agent('parent', 2)],
      nested_subagents: [
        { ...agent('middle', 1), parent_session_id: 'parent' },
        { ...agent('child', 0), parent_session_id: 'middle' },
      ],
    })
    function Count() {
      const child = chat('child', { parentId: 'middle' })
      return <>{useRelatedChatCount(main, [main, child], items, false)}</>
    }
    expect(draw(<Count />).textContent).toBe('3')
  })

  it('knows the loaded chats before the engine has answered', () => {
    function Count() {
      const fork = chat('f', { forkedFrom: 'main' })
      return <>{useRelatedChatCount(main, [main, fork], null, true)}</>
    }
    expect(draw(<Count />).textContent).toBe('1')
  })
})
