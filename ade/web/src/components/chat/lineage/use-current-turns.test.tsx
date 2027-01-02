// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { SubagentTurn } from '@/lib/backend/context-items'
import type { Conversation } from '@/types/chat'
import { useCurrentTurns } from './use-current-turns'

const agents = (status: Conversation['status']): Conversation[] => [
  {
    id: 'a',
    title: 'a',
    parentId: 'main',
    model: null,
    messages: [],
    status,
    createdAt: 1,
    updatedAt: 1,
  },
]

let root: Root
let current: readonly SubagentTurn[] | undefined
function Probe(props: { turns: SubagentTurn[]; chats: Conversation[] }) {
  current = useCurrentTurns(props.turns, props.chats, 'main')
  return null
}
const draw = (turns: SubagentTurn[], status: Conversation['status']) =>
  act(() => root.render(<Probe turns={turns} chats={agents(status)} />))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  vi.unstubAllGlobals()
})

describe('the turns as they were read', () => {
  // Prevents: an agent's second turn counting from the start of its first.
  it('leave out one that ended since, until they are read again', () => {
    const first = [{ session_id: 'a', started_at_ms: 1_000 }]
    draw(first, 'working')
    expect(current).toBe(first)
    draw(first, 'done')
    expect(current).toEqual([])
    draw(first, 'working')
    expect(current).toEqual([])
    const second = [{ session_id: 'a', started_at_ms: 9_000 }]
    draw(second, 'working')
    expect(current).toBe(second)
  })

  it('keep one that was read with its end', () => {
    const turns = [
      { session_id: 'a', started_at_ms: 1_000, ended_at_ms: 2_000 },
    ]
    draw(turns, 'working')
    draw(turns, 'done')
    expect(current).toEqual(turns)
  })
})
