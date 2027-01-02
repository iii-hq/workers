// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { NO_SNOOZING } from '@/hooks/use-chat-placement'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { PINNED_CONVERSATIONS_KEY } from '@/lib/pinned-conversations'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { useGoOn } from '../chat/use-go-on'
import { useSettleActions } from '../chat/use-settle-actions'
import { ConversationSidebar } from './ConversationSidebar'

const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

let root: Root
let host: HTMLElement
let show: (conversations: Conversation[]) => void
let shown: Conversation[]
/** What the engine was asked, and whether it does it. */
let calls: [string, unknown][]
let refuses: boolean
/** The engine takes its time with settling. */
let waits: Promise<void> | undefined
let left: (string | undefined)[]
let failure: string | null

const change = (id: string, extra: Partial<Conversation>) =>
  show(shown.map((c) => (c.id === id ? { ...c, ...extra } : c)))
const set = async (id: string, to: boolean) => {
  calls.push([id, to])
  const before = shown.find((c) => c.id === id)?.settled
  change(id, {
    settled: to ? { at: Date.now() } : undefined,
    ...(to && !refuses ? { snoozed: undefined } : {}),
  })
  await waits
  if (!refuses) return {}
  change(id, { settled: before })
  return { error: new Error('offline') }
}

function List({
  available,
  openId,
}: {
  available: boolean
  openId: string | null
}) {
  const [conversations, setConversations] = useState(shown)
  show = (next) => {
    shown = next
    setConversations(next)
  }
  failure = useListFailure()
  const settle = useSettleActions({
    settling: {
      available,
      set,
      now: (id) => shown.find((c) => c.id === id)?.settled,
    },
    snoozing: {
      ...NO_SNOOZING,
      set: async (id, to) => {
        calls.push([id, to])
        return {}
      },
    },
    conversations,
    listOrder: () => conversations.map((c) => c.id),
    goOn: useGoOn({
      listed: conversations,
      archived: [],
      openId,
      onLeave: (next) => {
        left.push(next)
        return next ?? 'new'
      },
    }),
  })
  return (
    <ConversationSidebar
      conversations={conversations}
      settle={settle}
      activeId={openId}
      onSelect={vi.fn()}
      onRename={vi.fn()}
      onRemove={vi.fn()}
    />
  )
}
function render(
  conversations: Conversation[],
  options: Partial<Parameters<typeof List>[0]> = {},
) {
  shown = conversations
  act(() =>
    root.render(
      <TooltipProvider>
        <List available openId={null} {...options} />
      </TooltipProvider>,
    ),
  )
}

const ids = () =>
  [...host.querySelectorAll('[data-conversation-id]')].map((r) =>
    r.getAttribute('data-conversation-id'),
  )
const header = () =>
  host.querySelector<HTMLElement>(
    '.conversation-group-header[data-shelf="settled"]',
  )
const labelled = (label: string) =>
  document.querySelector<HTMLElement>(`[aria-label="${label}"]`)
const click = (el: Element | null | undefined) =>
  act(async () => {
    if (!el) throw new Error('nothing to click')
    el.dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 1 }))
    await vi.advanceTimersByTimeAsync(0)
  })
const menuOf = async (title: string) => {
  await act(async () => {
    host
      .querySelector(`[aria-label="open ${title}"]`)
      ?.dispatchEvent(
        new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
      )
    await vi.advanceTimersByTimeAsync(0)
  })
  return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
    .filter((item) => !item.closest('[data-closed]'))
    .find((item) => /^(Settle|Reopen|Keep open)/.test(item.textContent ?? ''))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  calls = []
  left = []
  refuses = false
  waits = undefined
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => {
    // Let every offer run out: they are the page's, not this list's.
    await vi.advanceTimersByTimeAsync(10_000)
    root.unmount()
    tellListFailure(null)
  })
  host.remove()
  localStorage.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('settling a chat', () => {
  it('puts it under Settled at the click, folded, and back with Reopen', async () => {
    render([chat('a'), chat('b')])
    expect(header()).toBeNull()
    await click(labelled('settle a'))
    expect(calls).toEqual([['a', true]])
    expect(ids()).toEqual(['b'])
    expect(header()?.textContent).toBe('Settled1')
    await click(header())
    expect(ids()).toEqual(['b', 'a'])
    await click(labelled('reopen a'))
    expect(calls.at(-1)).toEqual(['a', false])
    expect(header()).toBeNull()
  })

  it('is in the menu, where archiving still is, and takes its button', async () => {
    render([chat('a')])
    expect(labelled('archive a')).toBeNull()
    const entry = await menuOf('a')
    expect(entry?.textContent).toBe('Settle')
    expect(document.body.textContent).toContain('Archive')
    await click(entry)
    expect(calls).toEqual([['a', true]])
  })

  it('offers nothing on an engine without it', async () => {
    render([chat('a')], { available: false })
    expect(labelled('settle a')).toBeNull()
    expect(labelled('archive a')).not.toBeNull()
    expect(await menuOf('a')).toBeUndefined()
  })

  it('leaves a pinned chat with the pins, and says why', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, JSON.stringify(['a']))
    render([chat('a'), chat('b')])
    const entry = await menuOf('a')
    expect(entry?.textContent).toBe('SettleUnpin it first')
    expect(entry?.hasAttribute('data-disabled')).toBe(true)
  })

  it('lets a settled chat that is pinned be opened again', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, JSON.stringify(['a']))
    render([chat('a', { settled: { at: 1 } }), chat('b')])
    expect(header()).toBeNull()
    expect(ids()).toEqual(['a', 'b'])
    await click(labelled('reopen a'))
    expect(calls).toEqual([['a', false]])
  })

  it.each([
    ['approval', 'Needs your approval first'],
    ['question', 'It needs you first'],
  ] as const)('holds one that waits with an open %s', async (needsYou, why) => {
    render([chat('a', { needsYou }), chat('b')])
    expect(labelled('settle a')).toBeNull()
    expect((await menuOf('a'))?.textContent).toBe(`Settle${why}`)
  })

  it('stands under Settled at once when it was snoozed', async () => {
    render([chat('a', { snoozed: { at: 1 }, settled: { at: 2 } })])
    expect(header()?.textContent).toBe('Settled1')
  })

  it('is one line under Settled, a card in the list', async () => {
    render([chat('a'), chat('b', { settled: { at: 1 } })])
    await click(header())
    const variant = (id: string) =>
      labelled(`open ${id}`)
        ?.closest('[data-row-variant]')
        ?.getAttribute('data-row-variant')
    expect([variant('a'), variant('b')]).toEqual(['card', 'slim'])
  })

  it('lists the last settled first', async () => {
    render([
      chat('early', { settled: { at: 1 }, updatedAt: 9 }),
      chat('late', { settled: { at: 2 } }),
    ])
    await click(header())
    expect(ids()).toEqual(['late', 'early'])
  })

  it('says nothing of "No chats yet" while there are only settled ones', () => {
    render([chat('a', { settled: { at: 1 } })])
    expect(ids()).toEqual([])
    expect(header()?.textContent).toBe('Settled1')
    expect(host.textContent).not.toMatch(/No (recent )?chats/)
  })
})

describe('what goes on in a settled chat', () => {
  const settled = { settled: { at: 1 } }
  it.each<[string, Conversation[]]>([
    ['it works', [chat('a', { ...settled, status: 'working' })]],
    [
      'its sub-agent works',
      [chat('a', settled), chat('s', { parentId: 'a', status: 'working' })],
    ],
    ['it asks something', [chat('a', { ...settled, needsYou: 'question' })]],
    [
      'its side chat waits for a yes',
      [
        chat('a', settled),
        chat('s', {
          sessionMetadata: { side_chat_of: 'a' },
          needsYou: 'approval',
        }),
      ],
    ],
    [
      'a sub-agent out of the list asks',
      [chat('a', { ...settled, asksBelow: 5 })],
    ],
  ])('keeps it in the list: %s', (_, conversations) => {
    render(conversations)
    expect(header()).toBeNull()
    expect(ids()).toContain('a')
  })
})

describe('a chat that still works', () => {
  it('says that it settles when it is done, and can be kept open', async () => {
    render([chat('a', { status: 'working' }), chat('b')], { openId: 'a' })
    await click(labelled('settle a'))
    expect(calls).toEqual([['a', true]])
    expect(currentUndo()?.text).toBe('Settles when it’s done')
    expect(ids()).toEqual(['a', 'b'])
    // It is not done, so it stays open.
    expect(left).toEqual([])
    expect((await menuOf('a'))?.textContent).toBe(
      'Keep openSettles when it’s done',
    )
    await click(labelled('keep open a'))
    expect(calls.at(-1)).toEqual(['a', false])
    expect(labelled('settle a')).not.toBeNull()
  })

  it('says that it needs the person when its turn ended on a question', async () => {
    render([chat('a', { needsYou: 'question', settled: { at: 1 } })])
    expect((await menuOf('a'))?.textContent).toBe(
      'Keep openSettled, but it needs you',
    )
  })

  it('folds away when its turn ends', async () => {
    render([chat('a', { status: 'working', settled: { at: 1 } }), chat('b')])
    expect(header()).toBeNull()
    act(() => change('a', { status: 'done' }))
    expect(ids()).toEqual(['b'])
    expect(header()?.textContent).toBe('Settled1')
  })
})

describe('taking it back', () => {
  const undo = () =>
    act(async () => {
      currentUndo()?.undo()
      await vi.advanceTimersByTimeAsync(0)
    })

  it('opens it again', async () => {
    render([chat('a'), chat('b')])
    await click(labelled('settle a'))
    expect(currentUndo()?.text).toBe('Chat settled')
    await undo()
    expect(calls).toEqual([
      ['a', true],
      ['a', false],
    ])
    expect(ids()).toEqual(['a', 'b'])
  })

  it('gives the snooze back that settling ended', async () => {
    render([chat('a', { snoozed: { at: 1 } })])
    const entry = await menuOf('a')
    if (!entry) {
      // It stands folded under Snoozed.
      await click(host.querySelector('.conversation-group-header'))
    }
    await click(await menuOf('a'))
    await undo()
    expect(calls).toEqual([
      ['a', true],
      ['a', {}],
    ])
  })

  it('takes a second undo before the engine has answered the first', async () => {
    render([chat('a'), chat('b')])
    await click(labelled('settle a'))
    await click(header())
    await act(async () => void (await vi.advanceTimersByTimeAsync(5)))
    await click(labelled('reopen a'))
    let answer = () => {}
    waits = new Promise((resolve) => {
      answer = resolve
    })
    await undo()
    await undo()
    expect(failure).toBeNull()
    expect(ids()).toEqual(['a', 'b'])
    await act(async () => answer())
  })

  it('does nothing to one that opened by itself, or was settled anew', async () => {
    render([chat('a'), chat('b')])
    await click(labelled('settle a'))
    act(() => change('a', { settled: undefined }))
    await undo()
    expect(calls).toEqual([['a', true]])
    await click(labelled('settle a'))
    act(() => change('a', { settled: { at: 99 } }))
    await undo()
    expect(calls).toHaveLength(2)
    expect(failure).toContain('elsewhere')
  })

  it('puts it to sleep again only after the engine has settled it', async () => {
    let answer = () => {}
    waits = new Promise((resolve) => {
      answer = resolve
    })
    render([chat('a', { snoozed: { at: 1 } })])
    await click(host.querySelector('.conversation-group-header'))
    await click(await menuOf('a'))
    await undo()
    expect(calls).toEqual([['a', true]])
    await act(async () => {
      answer()
      await vi.advanceTimersByTimeAsync(0)
    })
    expect(calls.at(-1)).toEqual(['a', {}])
  })

  it('goes back step by step, its own steps are no one else’s', async () => {
    render([chat('a'), chat('b')])
    await click(labelled('settle a'))
    await click(header())
    await act(async () => void (await vi.advanceTimersByTimeAsync(5)))
    await click(labelled('reopen a'))
    await undo()
    expect(ids()).toEqual(['b', 'a'])
    await undo()
    expect(failure).toBeNull()
    expect(ids()).toEqual(['a', 'b'])
  })

  it('stays in the list with the reason when the engine refuses', async () => {
    refuses = true
    render([chat('a'), chat('b')])
    await click(labelled('settle a'))
    expect(ids()).toEqual(['a', 'b'])
    expect(failure).toBe('The chat was not settled: offline')
    expect(currentUndo()).toBeNull()
  })
})

describe('the open chat', () => {
  it('goes on to the next open one, past what is settled', async () => {
    render([chat('a'), chat('b', { settled: { at: 1 } }), chat('c')], {
      openId: 'a',
    })
    await click(labelled('settle a'))
    expect(left).toEqual(['c'])
  })

  it('is left at once, and comes back when the engine refuses', async () => {
    let answer = () => {}
    waits = new Promise<void>((resolve) => {
      answer = resolve
    })
    refuses = true
    render([chat('a'), chat('b')], { openId: 'a' })
    await click(labelled('settle a'))
    expect(left).toEqual(['b'])
    await act(async () => answer())
    expect(left).toEqual(['b', 'a'])
  })

  it('stays when another one is settled', async () => {
    render([chat('a'), chat('b')], { openId: 'b' })
    await click(labelled('settle a'))
    expect(left).toEqual([])
  })
})
