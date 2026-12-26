// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'
import { deriveLineage } from './lineage-tree'
import { ThreadRelationshipsPanel } from './ThreadRelationshipsControl'

const drawn = vi.hoisted(() => [] as string[])
vi.mock('./ThreadRelationshipRow', () => ({
  ThreadRelationshipRow: ({ threadId }: { threadId: string }) => {
    drawn.push(threadId)
    return <button type="button">{threadId}</button>
  },
}))

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  parentId: id === 'main' ? undefined : 'main',
  status: 'working',
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

/** Everything around the rows is new each time, as while a reply streams. */
function draw(main: Conversation, agents: Conversation[]) {
  drawn.length = 0
  const side = {
    id: 'side',
    title: 'side',
    messageCount: 2,
    createdAt: 1,
    updatedAt: 1,
    running: false,
  }
  act(() =>
    root.render(
      <TooltipProvider>
        <ThreadRelationshipsPanel
          lineage={deriveLineage({
            conversation: main,
            conversations: [main, ...agents],
            connectionState: 'connected',
            sideChats: [{ ...side }],
          })}
          onOpenConversation={() => {}}
          sideChats={{
            onOpen: () => {},
            onKeep: () => {},
            onDelete: () => {},
          }}
          showEntries={() => []}
        />
      </TooltipProvider>,
    ),
  )
  return [...drawn]
}

describe('a family beside a streaming reply', () => {
  it('draws only the rows whose chat changed', () => {
    const agents = [chat('a'), chat('b'), chat('c')]
    expect(draw(chat('main'), agents)).toHaveLength(4)
    expect(draw(chat('main', { updatedAt: 2 }), agents)).toEqual([])
    const [a, , c] = agents
    expect(
      draw(chat('main'), [
        a,
        chat('b', { title: 'renamed' }),
        c,
      ] as typeof agents),
    ).toEqual(['b'])
  })
})
