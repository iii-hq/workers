// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import type { SnoozeWish } from '@/hooks/use-chat-placement'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { PINNED_CONVERSATIONS_KEY } from '@/lib/pinned-conversations'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { CustomSnoozeDialogHost } from '../chat/CustomSnoozeDialog'
import { useSnoozeActions } from '../chat/use-snooze-actions'
import { ConversationSidebar } from './ConversationSidebar'

const HOUR = 3_600_000
/** A Wednesday, ten in the morning. */
const NOW = new Date(2026, 3, 8, 10).getTime()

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
let calls: [string, SnoozeWish][]
let refuses: boolean
let answer: Promise<void> | undefined
let left: (string | undefined)[]
let failure: string | null
let actions: ReturnType<typeof useSnoozeActions>

const set = async (id: string, to: SnoozeWish) => {
  calls.push([id, to])
  const before = shown.find((c) => c.id === id)?.snoozed
  const put = (snoozed: Conversation['snoozed']) =>
    show(shown.map((c) => (c.id === id ? { ...c, snoozed } : c)))
  put(to ? { at: Date.now(), ...to } : undefined)
  await answer
  if (!refuses) return {}
  put(before)
  return { error: new Error('offline') }
}

function List({
  available,
  archive,
  openId,
  woken,
}: {
  available: boolean
  archive?: ArchivedConversations
  openId: string | null
  woken?: ReadonlySet<string>
}) {
  const [conversations, setConversations] = useState(shown)
  show = (next) => {
    shown = next
    setConversations(next)
  }
  failure = useListFailure()
  const snooze = useSnoozeActions({
    snoozing: {
      available,
      set,
      now: (id) => shown.find((c) => c.id === id)?.snoozed,
    },
    conversations,
    openId,
    onLeave: (next) => left.push(next),
  })
  actions = snooze
  return (
    <>
      <CustomSnoozeDialogHost />
      <ConversationSidebar
        conversations={conversations}
        archive={archive}
        snooze={snooze}
        woken={woken}
        activeId={openId}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
      />
    </>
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

const row = (title: string) =>
  host.querySelector<HTMLElement>(`[aria-label="open ${title}"]`)
const ids = () =>
  [...host.querySelectorAll('[data-conversation-id]')].map((r) =>
    r.getAttribute('data-conversation-id'),
  )
const header = () =>
  host.querySelector<HTMLElement>('.conversation-group-header[data-shelf]')
const labelled = (label: string) =>
  document.querySelector<HTMLElement>(`[aria-label="${label}"]`)
const click = (el: Element | null | undefined, detail = 1) =>
  act(async () => {
    if (!el) throw new Error('nothing to click')
    el.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }))
    await vi.advanceTimersByTimeAsync(0)
  })
const lines = () =>
  [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].filter(
    (item) => !item.closest('[data-closed]'),
  )
const line = (text: string) =>
  lines().find((item) => item.textContent?.startsWith(text))
/** The section of the sleeping ones, opened, for the button that wakes one. */
async function openShelf(title: string) {
  await click(header())
  return labelled(`wake ${title}`)
}
/** Opens the clock on a row and picks one of its times. */
async function pick(title: string, text: string, detail = 1) {
  await click(labelled(`snooze ${title}`))
  await click(line(text), detail)
}
async function rowMenu(title: string) {
  await act(async () => {
    row(title)?.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
    await vi.advanceTimersByTimeAsync(0)
  })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.setSystemTime(NOW)
  calls = []
  left = []
  refuses = false
  answer = undefined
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

describe('putting a chat to sleep', () => {
  it('offers the times with when that is, and moves the row at the click', async () => {
    render([chat('a'), chat('b')])
    expect(header()).toBeNull()
    await click(labelled('snooze a'))
    expect(lines().map((l) => l.textContent?.split(/\d/)[0])).toEqual([
      'In ',
      'In ',
      'This evening',
      'Tomorrow',
      'Next weekMon ',
      'Indefinitely',
      'Custom…',
    ])
    await click(line('In 3 hours'))
    expect(calls).toEqual([['a', { until: NOW + 3 * HOUR }]])
    expect(ids()).toEqual(['b'])
    expect(header()?.textContent).toBe('Snoozed1')
    await click(header())
    expect(row('a')?.textContent).toContain('3h')
  })

  it('counts from the click, and says when a time has passed meanwhile', async () => {
    render([chat('a')])
    await click(labelled('snooze a'))
    vi.setSystemTime(NOW + 9 * HOUR)
    await click(line('This evening'))
    expect(calls).toEqual([])
    expect(failure).toBe('That snooze time has passed. Choose another time.')
    await click(labelled('snooze a'))
    vi.setSystemTime(NOW + 9 * HOUR + 600_000)
    await click(line('In 1 hour'))
    expect(calls).toEqual([['a', { until: NOW + 10 * HOUR + 600_000 }]])
  })

  it('is in the row’s menu too, and has no end for "Indefinitely"', async () => {
    render([chat('a')])
    await rowMenu('a')
    await click(line('Snooze'))
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)))
    await click(line('Indefinitely'))
    expect(calls).toEqual([['a', {}]])
    await click(header())
    expect(row('a')?.textContent).toContain('∞')
  })

  it('takes a time of one’s own, and refuses one that has passed', async () => {
    render([chat('a')])
    await pick('a', 'Custom…')
    const dialog = document.querySelector('[role="dialog"]')
    const field = dialog?.querySelector<HTMLInputElement>('[type="date"]')
    const button = [...(dialog?.querySelectorAll('button') ?? [])].find(
      (b) => b.textContent === 'Snooze',
    )
    const write = (value: string) =>
      act(async () => {
        if (!field) throw new Error('no date field')
        Object.getOwnPropertyDescriptor(
          HTMLInputElement.prototype,
          'value',
        )?.set?.call(field, value)
        field.dispatchEvent(new Event('input', { bubbles: true }))
      })
    await write('2026-04-07')
    await click(button)
    expect(dialog?.querySelector('[role="alert"]')?.textContent).toBe(
      'Choose a valid date and time in the future.',
    )
    expect(calls).toEqual([])
    await write('2026-04-09')
    await click(button)
    // An hour from now is what the time field held.
    expect(calls).toEqual([
      ['a', { until: new Date(2026, 3, 9, 11).getTime() }],
    ])
  })

  it('lists the first to wake first, those for good last', async () => {
    render([
      chat('for good', { snoozed: { at: 1 } }),
      chat('later', { snoozed: { at: 1, until: NOW + 50 * HOUR } }),
      chat('soon', { snoozed: { at: 1, until: NOW + 0.75 * HOUR } }),
      chat('awake'),
    ])
    await click(header())
    expect(ids()).toEqual(['awake', 'soon', 'later', 'for good'])
    expect(row('soon')?.textContent).toContain('45m')
    expect(row('later')?.textContent).toContain('3d')
  })

  it('takes its sub-agents along, and keeps the open one in sight', async () => {
    const chats = [
      chat('main', { snoozed: { at: 1 } }),
      chat('sub', { parentId: 'main', status: 'working' }),
      chat('kept', {
        sessionMetadata: { side_chat_of: 'main', side_chat_keep: true },
      }),
      chat('other'),
    ]
    render(chats)
    expect(ids()).toEqual(['other'])
    expect(header()?.textContent).toBe('Snoozed2')
    render(chats, { openId: 'sub' })
    expect(ids()).toEqual(['other', 'main', 'sub'])
  })

  it('leaves Pinned for as long as it sleeps', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["a"]')
    render([chat('a', { snoozed: { at: 1 } }), chat('b')])
    expect(ids()).toEqual(['b'])
    act(() => show([chat('a'), chat('b')]))
    expect(ids()).toEqual(['a', 'b'])
    expect(row('a')?.dataset.pinned).toBe('true')
  })
})

describe('the open chat', () => {
  const three = [
    chat('a', { updatedAt: 3 }),
    chat('b', { updatedAt: 2 }),
    chat('c', { updatedAt: 1 }),
  ]

  it('gives way to the next one that is awake, once it sleeps', async () => {
    let done = () => {}
    answer = new Promise((resolve) => {
      done = resolve
    })
    const chats = [three[0], { ...three[1], snoozed: { at: 1 } }, three[2]]
    render(chats, { openId: 'a' })
    await pick('a', 'In 1 hour')
    expect(left).toEqual([])
    await act(async () => done())
    expect(left).toEqual(['c'])
  })

  it('passes over one that fell asleep elsewhere meanwhile', async () => {
    let done = () => {}
    answer = new Promise((resolve) => {
      done = resolve
    })
    render(three, { openId: 'a' })
    await pick('a', 'In 1 hour')
    act(() =>
      show(shown.map((c) => (c.id === 'b' ? { ...c, snoozed: { at: 1 } } : c))),
    )
    await act(async () => done())
    expect(left).toEqual(['c'])
  })

  it('goes past what is settled, also without the list’s order', async () => {
    const done = chat('b', { settled: { at: 1 }, updatedAt: 9 })
    render([chat('a'), done, chat('c')], { openId: 'a' })
    // As the command palette asks for it.
    await act(async () => {
      actions.snooze(['a'], {})
      await vi.advanceTimersByTimeAsync(0)
    })
    expect(left).toEqual(['c'])
  })

  it('starts over at the top after the last one, and else opens a new one', async () => {
    render(three, { openId: 'c' })
    await pick('c', 'In 1 hour')
    expect(left).toEqual(['a'])
    render([chat('only')], { openId: 'only' })
    act(() => show([chat('only')]))
    await pick('only', 'In 1 hour')
    expect(left).toEqual(['a', undefined])
  })

  it('stays when that fails, or was undone, or another one was snoozed', async () => {
    refuses = true
    render(three, { openId: 'a' })
    await pick('a', 'In 1 hour')
    expect(failure).toContain('The chat was not snoozed')
    refuses = false
    await pick('b', 'In 1 hour')
    let done = () => {}
    answer = new Promise((resolve) => {
      done = resolve
    })
    await pick('a', 'In 1 hour')
    await act(async () => currentUndo()?.undo())
    await act(async () => done())
    expect(left).toEqual([])
  })

  it('stays when it was woken in the same moment, or asks by now', async () => {
    for (const since of [
      { snoozed: undefined },
      { needsYou: 'approval' as const },
    ]) {
      let done = () => {}
      answer = new Promise((resolve) => {
        done = resolve
      })
      render(three, { openId: 'a' })
      act(() => show(three))
      await pick('a', 'In 1 hour')
      // Elsewhere, or by the engine.
      act(() => show(shown.map((c) => (c.id === 'a' ? { ...c, ...since } : c))))
      await act(async () => done())
      expect(left).toEqual([])
    }
  })
})

describe('taking it back', () => {
  it('wakes the chat, or brings back the time it had', async () => {
    const until = NOW + 5 * HOUR
    render([chat('a'), chat('b', { snoozed: { at: 1, until } })])
    await pick('a', 'In 1 hour')
    expect(currentUndo()?.text).toBe('Chat snoozed')
    await act(async () => currentUndo()?.undo())
    expect(calls.at(-1)).toEqual(['a', null])
    await click(header())
    await click(labelled('wake b'))
    expect(calls.at(-1)).toEqual(['b', null])
    expect(currentUndo()?.text).toBe('Chat woken')
    await act(async () => currentUndo()?.undo())
    expect(calls.at(-1)).toEqual(['b', { until }])
  })

  it('leaves a chat asleep no longer than it asks for nothing', async () => {
    render([chat('a', { snoozed: { at: 1 } }), chat('b')])
    await click(header())
    await click(labelled('wake a'))
    vi.setSystemTime(NOW + 1_000)
    act(() => show([chat('a', { needsYou: 'approval' }), chat('b')]))
    await act(async () => currentUndo()?.undo())
    expect(calls).toEqual([['a', null]])
    expect(failure).toBe('“a” stays as it is: it needs you now.')
  })

  it('leaves alone what was changed elsewhere since', async () => {
    render([chat('a'), chat('b', { snoozed: { at: 1 } })])
    await pick('a', 'In 1 hour')
    const other = { at: NOW + 500, until: NOW + 9 * HOUR }
    act(() =>
      show(shown.map((c) => (c.id === 'a' ? { ...c, snoozed: other } : c))),
    )
    await act(async () => currentUndo()?.undo())
    expect(calls).toHaveLength(1)
    expect(failure).toBe(
      '“a” stays as it is: it was snoozed or woken elsewhere since.',
    )
    // One that is awake again already is what the undo was for.
    act(() => tellListFailure(null))
    await click(labelled('wake b') ?? (await openShelf('b')))
    act(() =>
      show(shown.map((c) => (c.id === 'b' ? { ...c, snoozed: other } : c))),
    )
    await act(async () => currentUndo()?.undo())
    expect(calls).toHaveLength(2)
    expect(failure).toContain('“b” stays as it is')
  })

  it('has nothing to say about one that woke by itself', async () => {
    render([chat('a')])
    await pick('a', 'In 1 hour')
    act(() => show([chat('a')]))
    await act(async () => currentUndo()?.undo())
    expect(calls).toHaveLength(1)
    expect(failure).toBeNull()
  })

  it('offers nothing to undo when the engine refused', async () => {
    refuses = true
    render([chat('a')])
    await pick('a', 'In 1 hour')
    expect(currentUndo()).toBeNull()
    expect(ids()).toEqual(['a'])
    expect(failure).toBe('The chat was not snoozed: offline')
  })

  it('gets the focus when the keyboard did it, whose row is gone', async () => {
    render([chat('a'), chat('b')])
    await pick('a', 'In 1 hour', 0)
    await act(async () => void (await vi.advanceTimersByTimeAsync(50)))
    expect(document.activeElement?.textContent).toBe('Undo')
  })
})

describe('what may sleep', () => {
  it('is not a chat that waits for an approval, but one with a question', async () => {
    render([
      chat('held', { status: 'working', needsYou: 'approval' }),
      chat('asks', { needsYou: 'question' }),
      chat('works', { status: 'working' }),
    ])
    expect(labelled('snooze held')).toBeNull()
    expect(labelled('snooze asks')).not.toBeNull()
    expect(labelled('snooze works')).not.toBeNull()
    await rowMenu('held')
    expect(line('Snooze')?.textContent).toBe('SnoozeNeeds your approval first')
    expect(line('Snooze')?.getAttribute('aria-disabled')).toBe('true')
  })

  it('is no sub-agent and no side chat by itself', async () => {
    render([chat('alone', { parentId: 'further down' })])
    expect(labelled('snooze alone')).toBeNull()
    await rowMenu('alone')
    expect(line('Snooze')?.textContent).toBe('SnoozeGoes with its main chat')
  })

  it('is no archived chat; one that slept before stands in the archive', async () => {
    const archive = {
      available: true,
      chats: [chat('a', { snoozed: { at: 1 } })],
      below: [],
      hasMore: false,
      loading: false,
      failed: false,
      load: vi.fn(),
      set: vi.fn(),
      bringBack: vi.fn(),
    } as unknown as ArchivedConversations
    render([chat('b')], { archive })
    expect(header()).toBeNull()
    await click(host.querySelector('[data-archived]'))
    expect(ids()).toEqual(['b', 'a'])
    await rowMenu('a')
    expect(line('Snooze')).toBeUndefined()
    expect(line('Wake')).toBeUndefined()
  })
})

describe('waking', () => {
  it('comes when its time does, although nothing else happens', async () => {
    render([chat('a', { snoozed: { at: 1, until: NOW + HOUR } }), chat('b')], {
      woken: new Set(['a']),
    })
    expect(ids()).toEqual(['b'])
    await act(async () => void (await vi.advanceTimersByTimeAsync(HOUR - 1)))
    expect(ids()).toEqual(['b'])
    await act(async () => void (await vi.advanceTimersByTimeAsync(1)))
    expect(ids()).toEqual(['a', 'b'])
    expect(header()).toBeNull()
    expect(row('a')?.querySelector('[data-status="woke"]')).not.toBeNull()
  })

  it('is caught up with when the computer slept through it', async () => {
    render([chat('a', { snoozed: { at: 1, until: NOW + HOUR } })])
    // The clock moved on and no timer ran.
    vi.setSystemTime(NOW + 9 * HOUR)
    expect(ids()).toEqual([])
    await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)))
    expect(ids()).toEqual(['a'])
  })

  it('goes by the clock also when that is set back', async () => {
    // The page came up with the clock a day ahead.
    vi.setSystemTime(NOW + 24 * HOUR)
    render([
      chat('a', { snoozed: { at: 1, until: NOW + 20 * HOUR } }),
      chat('b'),
      chat('c'),
    ])
    expect(ids()).toEqual(['a', 'b', 'c'])
    vi.setSystemTime(NOW)
    await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)))
    expect(ids()).toEqual(['b', 'c'])
    await pick('b', 'In 1 hour')
    expect(ids()).toEqual(['c'])
  })

  it('is at once when it needs the person, not when its turn ends', async () => {
    const snoozed = { at: NOW, until: NOW + HOUR }
    const sleeps = chat('a', { snoozed, status: 'working' })
    render([sleeps, chat('b')])
    expect(ids()).toEqual(['b'])
    act(() => show([{ ...sleeps, status: 'done' }, chat('b')]))
    expect(ids()).toEqual(['b'])
    act(() => show([{ ...sleeps, needsYou: 'approval' }, chat('b')]))
    expect(ids()).toEqual(['a', 'b'])
  })

  it('says "Woke" in a word on one line too', () => {
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['user'], sort: 'activity', rows: 'compact' }),
    )
    render([chat('a')], { woken: new Set(['a']) })
    const woke = row('a')?.querySelector('[data-status="woke"]')
    expect(row('a')?.getAttribute('data-row-variant')).toBe('folder')
    expect(woke?.textContent).toBe('Woke')
    expect(woke?.querySelector('.sr-only')).toBeNull()
  })

  it('says "Woke" weaker than any other status', () => {
    render([chat('a', { status: 'working' }), chat('b')], {
      woken: new Set(['a', 'b']),
    })
    expect(row('a')?.querySelector('[data-status="woke"]')).toBeNull()
    expect(row('b')?.querySelector('[data-status="woke"]')).not.toBeNull()
  })
})

it('an engine without snooze has none of it', async () => {
  render([chat('a')], { available: false })
  expect(labelled('snooze a')).toBeNull()
  await rowMenu('a')
  expect(lines().map((l) => l.textContent)).toEqual([
    'Conversation details',
    'Pin',
    'Archive',
    'Delete',
  ])
})
