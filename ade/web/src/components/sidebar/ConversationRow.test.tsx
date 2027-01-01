// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { limitWaitRowWords } from '@/lib/limit-wait-words'
import type { Conversation } from '@/types/chat'
import { ConversationRow } from './ConversationRow'
import {
  COMPACT_ROW_VIEW,
  type ConversationRowView,
} from './conversation-thread'

function conversation(title: string, extra: Partial<Conversation> = {}) {
  return {
    id: 'test',
    title,
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  } satisfies Conversation
}

const CARD: ConversationRowView = { ...COMPACT_ROW_VIEW, variant: 'card' }
const renderCard = (title: string) => renderRow(title, {}, CARD)

/** Render an isolated conversation row for static accessibility assertions. */
function renderRow(
  title: string,
  extra: Partial<Conversation> = {},
  view = COMPACT_ROW_VIEW,
) {
  return renderToStaticMarkup(
    <ConversationRow
      conversation={conversation(title, extra)}
      active={false}
      onSelect={vi.fn()}
      onRename={vi.fn()}
      onRemove={vi.fn()}
      onTogglePin={vi.fn()}
      view={view}
    />,
  )
}

describe('ConversationRow row actions', () => {
  it('runs a light over the title while one is being written', () => {
    const at = { title_writing_at_ms: Date.now() }
    const html = renderRow('Mobile chat', { sessionMetadata: at })
    expect(html).toContain('data-title-writing')
    expect(html).toContain('aria-busy="true"')
    // Named once: the light repeats the words for the eye only.
    expect(html).toContain('aria-label="open Mobile chat"')
    expect(renderRow('Mobile chat')).not.toContain('data-title-writing')
  })

  it('is named by its title alone at rest, and shows its age', () => {
    const html = renderRow('Mobile chat', { updatedAt: Date.now() })
    expect(html).toContain('data-activity="idle"')
    expect(html).toContain('aria-label="open Mobile chat"')
    expect(html).not.toContain('aria-description')
    expect(html).not.toContain('data-status')
    expect(html).toContain('>now</span>')
  })

  it('says Working through every phase, and names the phase to a screen reader', () => {
    for (const [reason, activity, label] of [
      [undefined, 'thinking', 'working: thinking'],
      ['waiting for claude-opus-5-5', 'thinking', 'working: thinking'],
      ['running tools', 'functions', 'working: running functions'],
      ['compacting context', 'compacting', 'working: compacting context'],
    ] as const) {
      const html = renderRow('Hotel queue', {
        status: 'working',
        statusReason: reason,
      })
      expect(html).toContain(`data-activity="${activity}"`)
      expect(html).toContain('data-status="working"')
      expect(html).toContain('aria-label="open Hotel queue"')
      expect(html).toContain(`aria-description="${label}"`)
    }
  })

  it('marks a chat waiting on the reader’s answer', () => {
    const html = renderRow('Pick a stack', {
      status: 'done',
      statusReason: 'awaiting answer',
    })
    expect(html).toContain('data-activity="question"')
    expect(html).toContain('data-status="input"')
    expect(html).toContain('aria-label="open Pick a stack"')
    expect(html).toContain('aria-description="input: waiting for your answer"')
  })

  it('names an open form when asked and after a later turn', () => {
    for (const statusReason of ['awaiting answer', undefined]) {
      const html = renderRow('Setup', {
        status: 'done',
        statusReason,
        needsYou: 'form',
      })
      expect(html).toContain('data-status="form"')
      expect(html).toContain('>Private form</span>')
      expect(html).toContain(
        'aria-description="waiting for you to fill in a private form"',
      )
    }
  })

  it('marks a finished chat a live observer will notify as waiting, not idle', () => {
    const html = renderRow('Watch PR checks', {
      status: 'done',
      waitingOn: { observers: 2, labels: ['checks finish', 'PR merged'] },
    })
    expect(html).toContain('data-activity="observer"')
    expect(html).toContain('data-status="waiting"')
    expect(html).toContain(
      'aria-description="waiting on 2 observers: checks finish, pr merged"',
    )
  })

  it('lets working, error and question states win over a waiting observer', () => {
    const waitingOn = { observers: 1, labels: [] }
    for (const extra of [
      { status: 'working' as const },
      { status: 'error' as const },
      { status: 'done' as const, statusReason: 'awaiting answer' },
    ]) {
      const html = renderRow('Busy', { ...extra, waitingOn })
      expect(html).not.toContain('data-activity="observer"')
    }
  })

  it('keeps a waiting sub-agent apart from an inactive one', () => {
    const row = (extra: Partial<Conversation>) =>
      renderToStaticMarkup(
        <ConversationRow
          conversation={conversation('Child', { status: 'done', ...extra })}
          active={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          depth={1}
        />,
      )
    const waiting = row({ waitingOn: { observers: 1, labels: [] } })
    expect(waiting).toContain('data-status="waiting"')
    const resting = row({})
    expect(resting).toContain('data-activity="inactive"')
    expect(resting).not.toContain('data-status')
  })

  it('says Failed on an error, Done on a finish not read yet, nothing on a stop', () => {
    expect(renderRow('A', { status: 'error' })).toContain(
      'data-status="failed"',
    )
    const stopped = renderRow('B', { status: 'done', statusReason: 'stopped' })
    expect(stopped).toContain('data-activity="stopped"')
    expect(stopped).not.toContain('data-status')
    const finished = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('C', { status: 'done' })}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        finishedUnseen
      />,
    )
    expect(finished).toContain('data-status="done"')
    expect(finished).toContain('aria-label="open C"')
    expect(finished).toContain(
      'aria-description="done: finished, not read yet"',
    )
    // A plain finish that was seen rests.
    expect(renderRow('D', { status: 'done' })).toContain('data-activity="idle"')
  })

  it('says until when a chat waits for its limit', () => {
    const untilMs = new Date().setHours(23, 59, 0, 0) + 86_400_000
    const limited = {
      status: 'error',
      statusFailure: { code: 'llm.usage_limit' },
      carriesOn: { untilMs },
    } as const
    const html = renderRow('Port the tests', limited)
    const { short, long } = limitWaitRowWords(untilMs, { now: Date.now() })
    expect(html).toContain('data-status="waiting"')
    expect(html).toContain(short)
    expect(html).toContain(`waiting: ${long.toLowerCase()}`)
    expect(html).not.toContain('Limited')
    const past = renderRow('Port the tests', {
      ...limited,
      carriesOn: { untilMs: 1 },
    })
    expect(past).toContain('Waits to carry on')
    const provider = renderRow('Check the nightly build', {
      status: 'error',
      carriesOn: { untilMs, reason: 'provider_away' },
    })
    expect(provider).toContain('data-status="waiting"')
    expect(provider).toContain(short)
    expect(provider).toContain('waiting: no answer came through. tries again')
    expect(provider).not.toMatch(/Failed|usage limit/i)
    // For the moment before the harness has named a time.
    const soon = renderRow('Port the tests', { ...limited, carriesOn: {} })
    expect(soon).toContain('data-status="waiting"')
    expect(soon).toContain('waiting: usage limit reached. carries on by itself')
    expect(soon).not.toContain('Limited')
  })

  it('exposes a named menu trigger, and on a card a pin shortcut', () => {
    const html = renderCard('Mobile chat')
    expect(html).toContain('aria-label="more actions for Mobile chat"')
    expect(html).toContain('aria-label="pin Mobile chat"')
    expect(html).not.toContain('aria-label="rename Mobile chat"')
    expect(html).not.toContain('aria-label="delete Mobile chat"')
  })

  it('keeps the pin shortcut off coarse pointers', () => {
    const html = renderCard('Mobile chat')
    const label = html.indexOf('aria-label="pin Mobile chat"')
    const pin = html.slice(html.lastIndexOf('<button', label), label)
    expect(pin).toContain('data-pointer="fine"')
    expect(pin).not.toContain('pointer-coarse:min-h-12')
  })

  it('gives the surviving touch action a 48px coarse-pointer target', () => {
    const html = renderRow('Mobile chat')
    expect(html.match(/pointer-coarse:min-h-12/g)).toHaveLength(1)
    expect(html.match(/pointer-coarse:min-w-12/g)).toHaveLength(1)
  })

  it('shows the pin at rest on a pinned chat and offers to unpin it', () => {
    const html = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('Pinned chat')}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        pinned
        onTogglePin={vi.fn()}
        view={CARD}
      />,
    )
    expect(html).toContain('data-pinned="true"')
    // One pin: the shortcut in the controls is for the others.
    expect(html).not.toContain('data-row-pin')
    expect(html).toContain('aria-label="unpin Pinned chat"')
  })

  it('puts the controls after the time, whose place they take on hover', () => {
    const html = renderRow('Mobile chat')
    const time = html.indexOf('data-row-time')
    const controls = html.indexOf('data-row-controls')
    expect(time).toBeGreaterThan(html.indexOf('Mobile chat</span>'))
    expect(controls).toBeGreaterThan(time)
    expect(
      html.indexOf('aria-label="more actions for Mobile chat"'),
    ).toBeGreaterThan(controls)
  })

  it('says what is unsent and who ran the chat before', () => {
    const html = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('Handed over', {
          harness: 'codex',
          earlierHarnesses: ['cursor', 'codex'],
        })}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        unsentText="and then"
      />,
    )
    expect(html).toContain('aria-label="Unsent draft"')
    expect(html).toContain(
      'aria-description="not sent: and then, handed off from cursor"',
    )
  })

  it('is draggable only when it can be rearranged', () => {
    const reorder = {
      dragging: false,
      dropEdge: 'before' as const,
      onDragStart: vi.fn(),
      onDragOver: vi.fn(),
      onDrop: vi.fn(),
      onDragEnd: vi.fn(),
      onMove: vi.fn(),
      canMoveUp: true,
      canMoveDown: false,
    }
    const row = (withReorder: boolean) =>
      renderToStaticMarkup(
        <ConversationRow
          conversation={conversation('Pinned chat')}
          active={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          pinned
          onTogglePin={vi.fn()}
          reorder={withReorder ? reorder : undefined}
        />,
      )
    expect(row(true)).toContain('draggable="true"')
    expect(row(true)).toContain('data-drop="before"')
    expect(row(false)).not.toContain('draggable')
  })

  it('puts the sub-agent caret last, so hover actions never slide into its place', () => {
    const row = (props: { hasChildren?: boolean; caretColumn?: boolean }) =>
      renderToStaticMarkup(
        <ConversationRow
          conversation={conversation('Parent', { id: 'p' })}
          active={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          {...props}
        />,
      )

    const parent = row({ hasChildren: true, caretColumn: true })
    const caret = parent.indexOf('aria-label="collapse sub-agents"')
    expect(caret).toBeGreaterThan(
      parent.indexOf('aria-label="more actions for Parent"'),
    )
    expect(caret).toBeGreaterThan(parent.indexOf('data-row-time'))

    expect(parent).not.toContain('data-caret-placeholder')

    // A leaf keeps the caret's column empty only when the list has carets, and
    // gives it to its buttons while they show.
    expect(row({ caretColumn: true })).toContain(
      '<span aria-hidden="true" class="iii-ui-tree-item__caret group-hover/sidebar-row:hidden" data-caret-placeholder=""></span>',
    )
    expect(row({})).not.toContain('iii-ui-tree-item__caret')
  })

  it('leads a card with the caret, and on touch puts it before the status', () => {
    const html = (view: Partial<ConversationRowView>, parent: boolean) =>
      renderToStaticMarkup(
        <ConversationRow
          conversation={conversation('Parent', { id: 'p' })}
          active={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          pinned
          unsentText="and then"
          hasChildren={parent}
          caretColumn
          view={{
            ...COMPACT_ROW_VIEW,
            project: { name: 'acme-web', color: 'teal' },
            ...view,
          }}
        />,
      )
    const order = (markup: string, ...parts: string[]) => {
      const at = parts.map((part) => markup.indexOf(part))
      expect(at).not.toContain(-1)
      expect(at).toEqual([...at].sort((a, b) => a - b))
    }
    const caret = 'aria-label="collapse sub-agents"'
    for (const touch of [false, true]) {
      const card = html({ variant: 'card', touch }, true)
      // Ahead of the clipped part of the line, which would cut its target.
      order(card, 'data-row-line="top"', caret, 'overflow-x-clip')
      order(card, caret, 'aria-label="Unsent draft"', 'data-row-time')
      order(card, caret, 'aria-label="Pinned"', 'data-row-controls')
      // The status of every other card ends at the edge too.
      expect(html({ variant: 'card', touch }, false)).not.toContain(
        'data-caret-placeholder',
      )
    }
    const line = html({ variant: 'folder', touch: true }, true)
    order(line, 'data-row-title', caret, 'data-row-time', 'data-row-controls')
    expect(html({ variant: 'folder', touch: true }, false)).not.toContain(
      'data-caret-placeholder',
    )
  })

  it('names its session, since the model may rename the title', () => {
    const html = renderRow('Run printf with shell::exec', { id: 'session-42' })
    expect(html).toContain('data-conversation-id="session-42"')
  })

  it('escapes conversation titles in action labels', () => {
    expect(renderRow('Chat "one"')).toContain(
      'aria-label="more actions for Chat &quot;one&quot;"',
    )
  })

  it('keeps the age of an old chat one short unit wide', () => {
    const day = 86_400_000
    const age = (days: number) => {
      const html = renderRow('Old', { updatedAt: Date.now() - days * day })
      return html.match(/data-row-time[^>]*>([^<]+)</)?.[1]
    }
    expect(age(3)).toBe('3d')
    expect(age(20)).toBe('2w')
    expect(age(143)).toBe('4mo')
    expect(age(400)).toBe('1y')
  })
})

describe('ConversationRow menu', () => {
  let root: Root | null = null

  afterEach(() => {
    act(() => root?.unmount())
    root = null
    document.body.innerHTML = ''
    vi.unstubAllGlobals()
  })

  function mount(props: {
    onRemove: () => void
    onTogglePin: () => void
    onSelect: () => void
    pinned?: boolean
    reorder?: Parameters<typeof ConversationRow>[0]['reorder']
  }) {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    root = createRoot(document.body.appendChild(document.createElement('div')))
    act(() =>
      root?.render(
        <ConversationRow
          conversation={conversation('Mobile chat')}
          active={false}
          onRename={vi.fn()}
          {...props}
        />,
      ),
    )
  }

  const button = (label: string) =>
    [...document.querySelectorAll('button')].find(
      (el) => el.getAttribute('aria-label') === label,
    ) as HTMLButtonElement

  const open = () => {
    const trigger = button('more actions for Mobile chat')
    act(() => {
      trigger.dispatchEvent(
        new PointerEvent('pointerdown', { bubbles: true, button: 0 }),
      )
      trigger.click()
    })
  }

  const items = () =>
    [...document.querySelectorAll('[data-slot="dropdown-menu-item"]')].map(
      // The item's name, without its keyboard shortcut (⌥↑).
      (el) => el.textContent?.replace(/⌥.$/, '').trim(),
    )

  it('lists Conversation details, Pin and Delete, each with an icon', () => {
    const onSelect = vi.fn()
    mount({ onRemove: vi.fn(), onTogglePin: vi.fn(), onSelect })
    open()
    expect(items()).toEqual(['Conversation details', 'Pin', 'Delete'])
    for (const item of document.querySelectorAll(
      '[data-slot="dropdown-menu-item"]',
    )) {
      expect(item.querySelector('svg')).not.toBeNull()
    }
    expect(
      document
        .querySelector(
          '[data-slot="dropdown-menu-item"][data-variant="destructive"]',
        )
        ?.textContent?.trim(),
    ).toBe('Delete')
    // Opening the menu is not opening the chat.
    expect(onSelect).not.toHaveBeenCalled()
  })

  it('opens the chat from a tap on its time, which touch keeps on show', () => {
    const onSelect = vi.fn()
    mount({ onRemove: vi.fn(), onTogglePin: vi.fn(), onSelect })
    act(() =>
      (document.querySelector('[data-row-time]') as HTMLElement).click(),
    )
    expect(onSelect).toHaveBeenCalledTimes(1)
  })

  it('offers Unpin on a pinned chat and routes Delete to onRemove', () => {
    const onRemove = vi.fn()
    const onTogglePin = vi.fn()
    mount({ onRemove, onTogglePin, onSelect: vi.fn(), pinned: true })
    open()
    expect(items()).toEqual(['Conversation details', 'Unpin', 'Delete'])
    const del = [
      ...document.querySelectorAll<HTMLElement>(
        '[data-slot="dropdown-menu-item"]',
      ),
    ].find((el) => el.textContent?.trim() === 'Delete') as HTMLElement
    act(() => del.click())
    expect(onRemove).toHaveBeenCalledTimes(1)
  })

  it('offers Move up and Move down for a pinned chat that can be rearranged', () => {
    const onMove = vi.fn()
    mount({
      onRemove: vi.fn(),
      onTogglePin: vi.fn(),
      onSelect: vi.fn(),
      pinned: true,
      reorder: {
        dragging: false,
        onDragStart: vi.fn(),
        onDragOver: vi.fn(),
        onDrop: vi.fn(),
        onDragEnd: vi.fn(),
        onMove,
        canMoveUp: true,
        canMoveDown: false,
      },
    })
    open()
    expect(items()).toEqual(expect.arrayContaining(['Move up', 'Move down']))
    const item = (text: string) =>
      [
        ...document.querySelectorAll<HTMLElement>(
          '[data-slot="dropdown-menu-item"]',
        ),
      ].find((el) => el.textContent?.replace(/⌥.$/, '').trim() === text)
    expect(item('Move down')?.hasAttribute('data-disabled')).toBe(true)
    act(() => item('Move up')?.click())
    expect(onMove).toHaveBeenCalledWith(-1)
  })
})

describe('ConversationRow gestures', () => {
  let root: Root | null = null

  afterEach(() => {
    act(() => root?.unmount())
    root = null
    document.body.innerHTML = ''
    vi.unstubAllGlobals()
  })

  function mount(props: Partial<Parameters<typeof ConversationRow>[0]> = {}) {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    root = createRoot(document.body.appendChild(document.createElement('div')))
    act(() =>
      root?.render(
        <ConversationRow
          conversation={conversation('Mobile chat')}
          active={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          {...props}
        />,
      ),
    )
    return document.querySelector(
      '[aria-label="open Mobile chat"]',
    ) as HTMLElement
  }
  const send = (target: HTMLElement, event: Event) =>
    act(() => {
      target.dispatchEvent(event)
    })

  it('explains the form on the hover card without naming its contents', async () => {
    vi.useFakeTimers()
    try {
      const row = mount({
        view: CARD,
        conversation: conversation('Mobile chat', {
          needsYou: 'form',
          status: 'done',
          statusReason: 'Private title',
        }),
      })
      await act(async () => row.focus())
      await act(async () => void (await vi.runOnlyPendingTimersAsync()))
      const card = document.querySelector('[data-thread-hover-card]')
      expect(card?.textContent).toContain(
        'Waiting for you to fill in a private form',
      )
      expect(card?.textContent).not.toContain('Private title')
    } finally {
      vi.useRealTimers()
    }
  })

  it('opens the details dialog with a double-click and with F2', () => {
    const key = { key: 'F2', bubbles: true, cancelable: true }
    for (const event of [
      new MouseEvent('dblclick', { bubbles: true }),
      new KeyboardEvent('keydown', key),
    ]) {
      const row = mount()
      send(row, event)
      expect(document.querySelector('[role="dialog"]')).not.toBeNull()
      act(() => root?.unmount())
      root = null
    }
  })

  it('opens the ⋯ menu with a right-click, and not the chat', () => {
    const onSelect = vi.fn()
    const row = mount({ onSelect })
    send(
      row,
      new MouseEvent('contextmenu', {
        bubbles: true,
        cancelable: true,
        clientX: 40,
        clientY: 90,
      }),
    )
    expect(document.querySelector('[data-row-menu]')).not.toBeNull()
    expect(onSelect).not.toHaveBeenCalled()
  })

  it('pins and archives from the row, without opening the chat', () => {
    const calls = { open: vi.fn(), pin: vi.fn(), archive: vi.fn() }
    const row = mount({
      view: CARD,
      onSelect: calls.open,
      onTogglePin: calls.pin,
      onToggleArchive: calls.archive,
    })
    for (const name of ['pin Mobile chat', 'archive Mobile chat'])
      act(() =>
        (row.querySelector(`[aria-label="${name}"]`) as HTMLElement).click(),
      )
    expect(calls.pin).toHaveBeenCalledTimes(1)
    expect(calls.archive).toHaveBeenCalledTimes(1)
    expect(calls.open).not.toHaveBeenCalled()
  })

  /** The buttons of a row with these, in the order they stand in it. */
  const buttons = (props: Parameters<typeof mount>[0]) => {
    act(() => root?.unmount())
    return [...mount(props).querySelectorAll('button')].map((button) =>
      button.getAttribute('aria-label'),
    )
  }
  const full = {
    onTogglePin: vi.fn(),
    onToggleArchive: vi.fn(),
    unsentText: 'and then rename it',
    onDiscardDraft: vi.fn(),
  }

  it.each(['folder', 'slim'] as const)(
    'leaves the title of a one-line row its half (%s)',
    (variant) => {
      const view = { ...CARD, variant }
      const main = ['archive Mobile chat', 'more actions for Mobile chat']
      expect(buttons({ ...full, view })).toEqual(main)
      // A pinned one has a mark there, and not a button.
      expect(buttons({ ...full, view, pinned: true })).toEqual(main)
      expect(document.querySelector('[aria-label="Pinned"]')).not.toBeNull()
      // The caret of its sub-agents stays last.
      expect(buttons({ ...full, view, hasChildren: true })).toEqual([
        ...main,
        'collapse sub-agents',
      ])
    },
  )

  it('counts the snooze button in: beside a caret, archive is in the menu', () => {
    const snooze = { asleep: false, onSnooze: vi.fn(), onWake: vi.fn() }
    const view: typeof CARD = { ...CARD, variant: 'folder' }
    const names = ['snooze', 'archive', 'more actions for'].map(
      (name) => `${name} Mobile chat`,
    )
    expect(buttons({ ...full, view, snooze })).toEqual(names)
    expect(buttons({ ...full, view, snooze, hasChildren: true })).toEqual([
      names[0],
      names[2],
      'collapse sub-agents',
    ])
    expect(
      buttons({ ...full, view: CARD, snooze, hasChildren: true }),
    ).toContain('archive Mobile chat')
  })

  it('has in the menu of a one-line row what it has no button for', () => {
    const onDiscardDraft = vi.fn()
    const items = (view: typeof CARD) => {
      const row = mount({ ...full, view, onDiscardDraft })
      send(
        row,
        new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
      )
      return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
    }
    const names = (all: HTMLElement[]) => all.map((item) => item.textContent)
    expect(names(items(CARD))).not.toContain('Discard draft')
    act(() => root?.unmount())
    const menu = items({ ...CARD, variant: 'folder' })
    expect(names(menu)).toEqual([
      'Conversation details',
      'Pin',
      'Archive',
      'Discard draft',
      'Delete',
    ])
    // By a key: the focus goes on to Undo.
    act(() => menu[3].click())
    expect(onDiscardDraft).toHaveBeenCalledExactlyOnceWith(true)
  })

  it('keeps every button of a card', () => {
    expect(buttons({ ...full, view: CARD })).toEqual([
      'discard the draft of Mobile chat',
      'pin Mobile chat',
      'archive Mobile chat',
      'more actions for Mobile chat',
    ])
  })

  it('shows a plain pin on touch and unpins from the menu', () => {
    const onTogglePin = vi.fn()
    const row = mount({
      view: { ...CARD, touch: true },
      pinned: true,
      onTogglePin,
    })
    expect(row.querySelector('[aria-label="Pinned"]')).not.toBeNull()
    expect(row.querySelector('[aria-label="unpin Mobile chat"]')).toBeNull()
    send(
      row,
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
    const item = [
      ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ].find((entry) => entry.textContent === 'Unpin')
    send(
      item as HTMLElement,
      new MouseEvent('click', { bubbles: true, detail: 1 }),
    )
    expect(onTogglePin).toHaveBeenCalledExactlyOnceWith(false)
  })

  it("discards from the menu on touch, not from a card's middle", () => {
    const onDiscardDraft = vi.fn()
    const row = mount({
      ...full,
      view: { ...CARD, touch: true },
      onDiscardDraft,
    })
    expect(row.querySelector('[aria-label^="discard the draft"]')).toBeNull()
    send(
      row,
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
    const item = [
      ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ].find((entry) => entry.textContent === 'Discard draft')
    act(() => item?.click())
    expect(onDiscardDraft).toHaveBeenCalledTimes(1)
  })

  it('lets keys on its buttons reach the app, and does nothing with them', () => {
    const onSelect = vi.fn()
    const heard = vi.fn()
    window.addEventListener('keydown', heard)
    const row = mount({ view: CARD, onSelect, onTogglePin: vi.fn() })
    const pin = row.querySelector('[aria-label="pin Mobile chat"]')
    send(
      pin as HTMLElement,
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
    )
    window.removeEventListener('keydown', heard)
    expect(heard).toHaveBeenCalledTimes(1)
    expect(onSelect).not.toHaveBeenCalled()
  })

  it('moves with ⌥↑ and ⌥↓, as far as it can', () => {
    const onMove = vi.fn()
    const row = mount({
      reorder: {
        dragging: false,
        onDragStart: vi.fn(),
        onDragOver: vi.fn(),
        onDrop: vi.fn(),
        onDragEnd: vi.fn(),
        onMove,
        canMoveUp: true,
        canMoveDown: false,
      },
    })
    for (const key of ['ArrowUp', 'ArrowDown'])
      send(
        row,
        new KeyboardEvent('keydown', {
          key,
          altKey: true,
          bubbles: true,
          cancelable: true,
        }),
      )
    expect(onMove.mock.calls).toEqual([[-1]])
  })
})
