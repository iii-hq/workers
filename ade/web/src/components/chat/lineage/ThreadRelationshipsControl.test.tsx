// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Conversation } from '@/types/chat'
import { deriveLineage } from './lineage-tree'
import { ThreadRelationshipsPanel } from './ThreadRelationshipsControl'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => new Promise(() => {}),
}))

let root: Root
let host: HTMLElement
const open = vi.fn()

function chat(id: string, status: Conversation['status']): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    parentId: id === 'main' ? undefined : 'main',
    status,
    createdAt: 100 - (Number(id.replace(/\D/g, '')) || 0),
    updatedAt: 1,
  }
}
/** Draw `a1`, `a2`, … as sub-agents of `main` with these states. */
function draw(states: Record<string, Conversation['status']>) {
  const main = chat('main', 'done')
  const lineage = deriveLineage({
    conversation: main,
    conversations: Object.entries(states).map(([id, s]) => chat(id, s)),
    connectionState: 'connected',
  })
  act(() =>
    root.render(
      <TooltipProvider>
        <ThreadRelationshipsPanel lineage={lineage} onOpenConversation={open} />
      </TooltipProvider>,
    ),
  )
}
const ids = () =>
  [...host.querySelectorAll('[data-lineage-row]')].map((row) =>
    row.getAttribute('data-lineage-row'),
  )
const row = (id: string) =>
  host.querySelector(`[data-lineage-row="${id}"] button`) as HTMLButtonElement
const pressable = (text: string) =>
  [...host.querySelectorAll('button')].find((el) =>
    el.textContent?.startsWith(text),
  )
const pointer = (type: 'pointerover' | 'pointerout', target: Element) =>
  act(() => {
    target.dispatchEvent(
      new MouseEvent(type, { bubbles: true, relatedTarget: document.body }),
    )
  })
const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  open.mockReset()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('a list in use', () => {
  const before = { a1: 'working', a2: 'working', a3: 'done' } as const
  const after = { a1: 'done', a2: 'working', a3: 'working' } as const

  it('sorts at once while nobody is in it', () => {
    draw(before)
    expect(ids()).toEqual(['a1', 'a2'])
    draw(after)
    expect(ids()).toEqual(['a2', 'a3'])
  })

  it('moves no row under the pointer, and moves them after it left', () => {
    draw(before)
    pointer('pointerover', row('a1'))
    draw(after)
    expect(ids()).toEqual(['a1', 'a2'])
    // The row is live all the same, and a click lands on the chat it shows.
    expect(row('a1').getAttribute('aria-label')).toContain(', done')
    act(() => row('a1').click())
    expect(open).toHaveBeenCalledWith('a1')
    pointer('pointerout', row('a1'))
    wait(100)
    expect(ids()).toEqual(['a1', 'a2'])
    wait(200)
    expect(ids()).toEqual(['a2', 'a3'])
  })

  it('moves no row while the keyboard is in it', () => {
    draw(before)
    vi.spyOn(row('a1'), 'matches').mockReturnValue(true)
    act(() => row('a1').focus())
    draw(after)
    wait(5_000)
    expect(ids()).toEqual(['a1', 'a2'])
    expect(document.activeElement).toBe(row('a1'))
    act(() => row('a1').blur())
    wait(300)
    expect(ids()).toEqual(['a2', 'a3'])
  })

  it('is not held by the focus a mouse click leaves behind', () => {
    draw(before)
    vi.spyOn(row('a1'), 'matches').mockReturnValue(false)
    act(() => row('a1').focus())
    draw(after)
    expect(ids()).toEqual(['a2', 'a3'])
  })

  it('lets go when the focused row is deleted', () => {
    draw(before)
    vi.spyOn(row('a1'), 'matches').mockReturnValue(true)
    act(() => row('a1').focus())
    draw({ a2: 'done', a3: 'working' })
    wait(300)
    draw({ a2: 'done', a3: 'working' })
    expect(ids()).toEqual(['a3'])
  })

  it('holds the rows in an open "Previous agents" too', () => {
    const family = (...ids: string[]) =>
      act(() => {
        const under = ids.map((id) => ({ ...chat(id, 'done'), parentId: 'a1' }))
        const lineage = deriveLineage({
          conversation: chat('main', 'done'),
          conversations: [chat('a1', 'done'), ...under],
          connectionState: 'connected',
        })
        root.render(
          <TooltipProvider>
            <ThreadRelationshipsPanel
              lineage={lineage}
              onOpenConversation={open}
            />
          </TooltipProvider>,
        )
      })
    family('b2')
    act(() => pressable('Previous agents')?.click())
    expect(ids()).toEqual(['a1', 'b2'])
    pointer('pointerover', row('a1'))
    family('b1', 'b2')
    expect(ids()).toEqual(['a1', 'b2'])
    act(() => pressable('Show 1 new')?.click())
    expect(ids()).toEqual(['a1', 'b1', 'b2'])
  })

  it('offers a chat that arrives meanwhile below the others', () => {
    draw(before)
    pointer('pointerover', row('a1'))
    draw({ ...before, a0: 'working' })
    expect(ids()).toEqual(['a1', 'a2'])
    act(() => pressable('Show 1 new')?.click())
    expect(ids()).toEqual(['a0', 'a1', 'a2'])
  })
})

describe('previous agents', () => {
  it('stay folded until asked for, with the failed ones counted', () => {
    draw({ a1: 'working', a2: 'done', a3: 'error' })
    expect(ids()).toEqual(['a1'])
    const fold = pressable('Previous agents')
    expect(fold?.textContent).toBe('Previous agents1 failed2')
    expect(fold?.getAttribute('aria-expanded')).toBe('false')
    act(() => fold?.click())
    expect(ids()).toEqual(['a1', 'a2', 'a3'])
    // Open, the header says no count.
    expect(fold?.textContent).toBe('Previous agents1 failed')
  })
})
