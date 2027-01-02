// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import type { Conversation } from '@/types/chat'
import type { EngineSubagent, LineageThreadsInput } from './lineage-threads'
import { deriveLineage } from './lineage-tree'
import { ThreadRelationshipsPanel } from './ThreadRelationshipsControl'

const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))

let root: Root
let host: HTMLElement
const open = vi.fn()
const openedInMain = vi.fn()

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
function draw(
  states: Record<string, Conversation['status']>,
  link: Partial<Conversation> = {},
  each: Partial<Conversation> = {},
  /** Agents this tab has not loaded, with what the engine says of them. */
  engine: Record<string, string> = {},
) {
  show({
    conversation: { ...chat('main', 'done'), ...link },
    conversations: Object.entries(states).map(([id, s]) => ({
      ...chat(id, s),
      ...each,
    })),
    connectionState: 'connected',
    engineSubagents: Object.entries(engine).map(([session_id, status]) => ({
      session_id,
      title: session_id,
      status,
      started_at_ms: 1,
    })),
  })
}
function show(input: LineageThreadsInput) {
  const lineage = deriveLineage(input)
  act(() =>
    root.render(
      <TooltipProvider>
        <ThreadRelationshipsPanel
          lineage={lineage}
          onOpenConversation={open}
          onOpenedInMain={openedInMain}
        />
      </TooltipProvider>,
    ),
  )
}
/** Agents this tab has not loaded, as the engine lists them. */
const showUnloaded = (
  agents: (Partial<EngineSubagent> & { session_id: string })[],
  turns: LineageThreadsInput['turns'] = [],
) =>
  show({
    conversation: chat('main', 'done'),
    conversations: [],
    connectionState: 'connected',
    engineSubagents: agents.map((agent) => ({
      title: agent.session_id,
      status: 'running',
      started_at_ms: 1,
      ...agent,
    })),
    turns,
  })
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
  openedInMain.mockReset()
  mocks.call.mockReset()
  mocks.call.mockReturnValue(new Promise(() => {}))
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

  // Prevents: a chat that arrives later staying behind "Show 1 new".
  it('lets go when the last row goes from under the pointer', () => {
    draw({ a1: 'working' })
    pointer('pointerover', row('a1'))
    draw({})
    wait(300)
    draw({ a1: 'working', a2: 'working' })
    expect(ids()).toEqual(['a1', 'a2'])
    expect(pressable('Show')).toBeUndefined()
  })

  // Prevents: a note that comes in under one agent and moves the next one's
  // Stop button from under the pointer.
  it('brings no note about agents not loaded while it is in use', () => {
    const note = () => host.querySelector('[data-lineage-unloaded="a1"]')
    const agents = (descendants: number) =>
      showUnloaded([{ session_id: 'a1', descendants }, { session_id: 'a2' }])
    agents(0)
    pointer('pointerover', row('a2'))
    agents(1)
    expect(note()).toBeNull()
    pointer('pointerout', row('a2'))
    wait(300)
    expect(note()?.textContent).toContain('1 more agent under it')

    pointer('pointerover', row('a2'))
    agents(2)
    expect(note()?.textContent).toContain('2 more agents under it')
    agents(0)
    expect(note()?.textContent).toBe('\u00a0')
    pointer('pointerout', row('a2'))
    wait(300)
    expect(note()).toBeNull()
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
  it('keeps usage limits distinct from failures, even when folded', () => {
    draw(
      { a1: 'error', a2: 'done' },
      {},
      {
        statusFailure: { code: 'llm.usage_limit' },
      },
    )
    expect(ids()).toEqual([])
    expect(host.querySelector('p')?.textContent).toBe(
      '2 helpers: 1 done, 1 limited',
    )
    const fold = pressable('Previous agents')
    expect(fold?.textContent).toBe('Previous agents1 limited2')
    act(() => fold?.click())
    expect(row('a1').textContent).toContain('Limited')
  })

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

describe('the helpers summary', () => {
  const summary = () => host.querySelector('p')?.textContent

  it('counts folded helpers and updates while the row order is held', () => {
    draw({ a1: 'working', a2: 'working', a3: 'done' })
    expect(summary()).toBe('3 helpers: 2 at work, 1 done')
    expect(ids()).toEqual(['a1', 'a2'])
    pointer('pointerover', row('a1'))
    draw({ a1: 'done', a2: 'working', a3: 'done', a4: 'working' })
    expect(summary()).toBe('4 helpers: 2 at work, 2 done')
    expect(ids()).toEqual(['a1', 'a2'])
  })

  // Prevents: a line that comes in above the rows and puts another agent's Stop
  // button under the pointer.
  it('neither comes nor goes while the list is in use', () => {
    draw({ a1: 'working' })
    pointer('pointerover', row('a1'))
    draw({ a1: 'working', a2: 'working' })
    expect(host.querySelector('p')).toBeNull()
    pointer('pointerout', row('a1'))
    wait(300)
    expect(summary()).toBe('2 helpers: 2 at work')

    pointer('pointerover', row('a1'))
    draw({ a1: 'working' })
    expect(summary()).toBe('\u00a0')
    pointer('pointerout', row('a1'))
    wait(300)
    expect(host.querySelector('p')).toBeNull()
  })

  it('shows no summary for one helper', () => {
    draw({ a1: 'working' })
    expect(host.querySelector('p')).toBeNull()
  })
})

describe('opening a chat', () => {
  const main = vi.fn()
  let off = () => {}
  beforeEach(() => {
    main.mockReset()
    off = setMentionSessionOpener(main)
    draw({ a1: 'working' }, { parentId: 'boss' })
  })
  afterEach(() => off())
  const fire = (id: string, event: Event) =>
    act(() => void row(id).dispatchEvent(event))
  const click = (init: MouseEventInit = {}) =>
    new MouseEvent('click', { bubbles: true, ...init })

  it('opens an agent beside, the parent in its place', () => {
    fire('a1', click())
    expect(open).toHaveBeenCalledWith('a1')
    expect(main).not.toHaveBeenCalled()
    fire('boss', click())
    expect(main).toHaveBeenCalledWith('boss')
    expect(open).toHaveBeenCalledTimes(1)
  })

  // Prevents: a phone's drawer staying open over the chat it opened.
  it('says that it opened one in the main chat, and only then', () => {
    fire('a1', click())
    expect(openedInMain).not.toHaveBeenCalled()
    fire('boss', click())
    expect(openedInMain).toHaveBeenCalledTimes(1)
  })

  // Not a Mac here: Ctrl is the modifier.
  it.each([
    ['a click with the modifier', () => click({ ctrlKey: true })],
    [
      'a middle click',
      () => new MouseEvent('auxclick', { bubbles: true, button: 1 }),
    ],
    [
      'Enter with the modifier',
      () =>
        new KeyboardEvent('keydown', {
          bubbles: true,
          key: 'Enter',
          ctrlKey: true,
        }),
    ],
  ])('takes the other place on %s', (_name, event) => {
    fire('a1', event())
    expect(main).toHaveBeenCalledWith('a1')
    expect(open).not.toHaveBeenCalled()
    fire('boss', event())
    expect(open).toHaveBeenCalledWith('boss')
  })

  it('offers both in the menu, which a right click opens too', () => {
    fire(
      'a1',
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
    wait(100)
    const items = [...document.querySelectorAll('[role="menuitem"]')]
    expect(items.map((el) => el.textContent)).toEqual([
      'Open beside',
      'Open in the main chat',
      'Stop',
      'Details',
    ])
    act(() => (items[1] as HTMLElement).click())
    expect(main).toHaveBeenCalledWith('a1')
  })

  it('opens beside where there is no main chat to change', () => {
    off()
    fire('boss', click())
    expect(open).toHaveBeenCalledWith('boss')
  })
})

describe('stopping a sub-agent', () => {
  const stopButton = (id: string) =>
    host.querySelector<HTMLButtonElement>(`[aria-label="Stop ${id}"]`)
  const press = (id: string) =>
    act(async () => {
      stopButton(id)?.click()
      await vi.advanceTimersByTimeAsync(0)
    })

  it('is offered only while there is a turn to stop', () => {
    draw({ a1: 'working', a2: 'done', a3: 'error' })
    act(() => pressable('Previous agents')?.click())
    expect(stopButton('a1')).not.toBeNull()
    expect(stopButton('a2')).toBeNull()
    expect(stopButton('a3')).toBeNull()
  })

  it('stops that chat, once, and does not open it', async () => {
    draw({ a1: 'working' })
    await press('a1')
    expect(stopButton('a1')?.disabled).toBe(true)
    await press('a1')
    expect(mocks.call.mock.calls).toEqual([
      ['harness::stop', { session_id: 'a1', quiet_deadlines: true }],
    ])
    expect(open).not.toHaveBeenCalled()
  })

  it('waits while the accepted stop takes hold', () => {
    draw({ a1: 'working' }, {}, { statusReason: 'stopping' })
    // Still at work, so still in its place, but there is nothing more to press.
    expect(ids()).toEqual(['a1'])
    expect(stopButton('a1')?.disabled).toBe(true)
  })

  it('waits for one only the engine knows, until its turn has ended', async () => {
    mocks.call.mockResolvedValue({ stopping: true })
    const engine = (status: string) => draw({}, {}, {}, { a1: status })
    engine('running')
    await press('a1')
    expect(stopButton('a1')?.disabled).toBe(true)
    engine('running')
    expect(stopButton('a1')?.disabled).toBe(true)
    engine('cancelled')
    act(() => pressable('Previous agents')?.click())
    expect(stopButton('a1')).toBeNull()
    // Started again since: it can be stopped again.
    engine('running')
    expect(stopButton('a1')?.disabled).toBe(false)
  })

  it('is offered for one not loaded that waits on a call, not on an answer', () => {
    showUnloaded([
      { session_id: 'a1', phase: 'waiting' },
      { session_id: 'a2', status: 'done', awaiting_answer: true },
    ])
    expect(stopButton('a1')?.disabled).toBe(false)
    expect(row('a2')).not.toBeNull()
    expect(stopButton('a2')).toBeNull()
  })

  // Prevents: an answer that comes late taking Stop away from the next turn.
  it('keeps an accepted stop for the turn it was asked for', async () => {
    let answer = (_: { stopping: boolean }) => {}
    mocks.call.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const turn = (started_at_ms: number) =>
      showUnloaded(
        [{ session_id: 'a1' }],
        [{ session_id: 'a1', started_at_ms }],
      )
    turn(1_000)
    await press('a1')
    expect(stopButton('a1')?.disabled).toBe(true)
    turn(9_000)
    await act(async () => {
      answer({ stopping: true })
      await vi.advanceTimersByTimeAsync(0)
    })
    expect(stopButton('a1')?.disabled).toBe(false)
  })

  it('takes one that finished in the meantime as stopped', async () => {
    mocks.call.mockResolvedValue({ stopping: false })
    draw({ a1: 'working' })
    await press('a1')
    expect(host.querySelector('[role="alert"]')).toBeNull()
    expect(stopButton('a1')?.disabled).toBe(false)
  })

  it('says when it could not, and can be asked again', async () => {
    mocks.call.mockRejectedValue(new Error('engine is away'))
    draw({ a1: 'working' })
    await press('a1')
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      'engine is away',
    )
    expect(stopButton('a1')?.disabled).toBe(false)
  })
})
