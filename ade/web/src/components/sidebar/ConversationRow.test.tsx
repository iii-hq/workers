// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { CHAT_DRAG_MIME } from '@/lib/chat-drag'
import { setHarnessCatalogForTests } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import { ConversationRow } from './ConversationRow'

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

/** Render an isolated conversation row for static accessibility assertions. */
function renderRow(title: string, extra: Partial<Conversation> = {}) {
  return renderToStaticMarkup(
    <ConversationRow
      conversation={conversation(title, extra)}
      active={false}
      onSelect={vi.fn()}
      onRename={vi.fn()}
      onRemove={vi.fn()}
      onTogglePin={vi.fn()}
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

  it('opens with the title: a plain chat carries no leading dot or mark', () => {
    const html = renderRow('Mobile chat')
    expect(html).not.toContain('iii-ui-tree-item__icon')
    expect(html.indexOf('Mobile chat')).toBeGreaterThan(0)
  })

  it('leads every title with one state glyph, so titles share a column', () => {
    const html = renderRow('Mobile chat')
    const glyph = html.indexOf('class="dot-matrix"')
    expect(glyph).toBeGreaterThan(0)
    expect(glyph).toBeLessThan(html.indexOf('Mobile chat</'))
    expect(html).toContain('data-activity="idle"')
    expect(html).not.toContain('data-attention')
    // At rest the row's name is just the title.
    expect(html).toContain('aria-label="open Mobile chat"')
  })

  it('draws no profile or spawn icon, only the state glyph', () => {
    const html = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('Child', {
          agentProfile: {
            id: 'p',
            name: 'Design',
            icon: 'design',
            color: 'blue',
          },
          spawnedBy: 'observer',
        })}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        depth={1}
      />,
    )
    expect(html).not.toContain('iii-ui-tree-item__icon')
    expect(html).not.toContain('data-icon=')
    // The profile is still named, in the glyph's tooltip.
    expect(html).toContain('title="Idle · Design"')
  })

  it('runs a blue pattern per working phase and names it', () => {
    for (const [reason, activity, label] of [
      [undefined, 'thinking', 'thinking'],
      ['waiting for claude-opus-5-5', 'thinking', 'thinking'],
      ['running tools', 'functions', 'running functions'],
      ['compacting context', 'compacting', 'compacting context'],
    ] as const) {
      const html = renderRow('Hotel queue', {
        status: 'working',
        statusReason: reason,
      })
      expect(html).toContain(`data-activity="${activity}"`)
      expect(html).toContain('data-attention="true"')
      expect(html).toContain('aria-label="open Hotel queue"')
      expect(html).toContain(`aria-description="${label}"`)
    }
  })

  it('marks a chat waiting on the reader’s answer in amber', () => {
    const html = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('Pick a stack', {
          status: 'done',
          statusReason: 'awaiting answer',
        })}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
      />,
    )
    expect(html).toContain('data-activity="question"')
    expect(html).toContain('data-tone="amber"')
    // One line: the glyph says it, no status text under the title.
    expect(html).not.toContain('Waiting for you<')
    expect(html).toContain('aria-label="open Pick a stack"')
    expect(html).toContain('aria-description="waiting for your answer"')
  })

  it('marks a finished chat a live observer will notify as waiting, not idle', () => {
    const html = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('Watch PR checks', {
          status: 'done',
          waitingOn: { observers: 2, labels: ['checks finish', 'PR merged'] },
        })}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
      />,
    )
    expect(html).toContain('data-activity="observer"')
    expect(html).toContain(
      'title="Waiting on 2 observers: checks finish, PR merged"',
    )
    // One line: no status words under the title.
    expect(html).not.toContain('Waiting on 2 observers</span>')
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

  it('keeps a waiting sub-agent out of the inactive look', () => {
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
    expect(waiting).toContain('data-activity="observer"')
    expect(waiting).not.toContain('data-inactive')
    const resting = row({})
    expect(resting).toContain('data-activity="inactive"')
    expect(resting).toContain('data-inactive="true"')
  })

  it('shows red on error, grey on a stop, green on a finish not read yet', () => {
    expect(renderRow('A', { status: 'error' })).toContain('data-tone="red"')
    const stopped = renderRow('B', { status: 'done', statusReason: 'stopped' })
    expect(stopped).toContain('data-activity="stopped"')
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
    expect(finished).toContain('data-tone="green"')
    expect(finished).toContain('aria-label="open C"')
    expect(finished).toContain('aria-description="finished, not read yet"')
    // A plain finish that was seen rests.
    expect(renderRow('D', { status: 'done' })).toContain('data-activity="idle"')
  })

  it('exposes a named menu trigger and a pin shortcut', () => {
    const html = renderRow('Mobile chat')
    expect(html).toContain('aria-label="more actions for Mobile chat"')
    expect(html).toContain('aria-label="pin Mobile chat"')
    expect(html).not.toContain('aria-label="rename Mobile chat"')
    expect(html).not.toContain('aria-label="delete Mobile chat"')
  })

  it('keeps the pin shortcut off coarse pointers', () => {
    const html = renderRow('Mobile chat')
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
      />,
    )
    expect(html).toContain('data-pinned="true"')
    expect(html).toContain('data-pinned-mark=""')
    expect(html).toContain('aria-label="unpin Pinned chat"')
  })

  it('keeps the pin left of the cell the time and the ⋯ share', () => {
    /* The ⋯ takes the time's place at the far right on hover; the pin has
       its own place before that cell, so it never moves under the pointer. */
    const html = renderToStaticMarkup(
      <ConversationRow
        conversation={conversation('Pinned chat')}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        pinned
        onTogglePin={vi.fn()}
      />,
    )
    const pin = html.indexOf('aria-label="unpin Pinned chat"')
    const slot = html.indexOf('class="conversation-row__slot"')
    const meta = html.indexOf('class="iii-ui-tree-item__meta"')
    const trigger = html.indexOf('aria-label="more actions for Pinned chat"')

    expect(pin).toBeGreaterThan(-1)
    expect(slot).toBeGreaterThan(pin)
    expect(meta).toBeGreaterThan(slot)
    expect(trigger).toBeGreaterThan(meta)
  })

  it('shows the grip and the drop edge only when it can be rearranged', () => {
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
    expect(row(true)).toContain('reorder-grip')
    // Any chat can be dragged into a message.
    expect(row(false)).toContain('draggable="true"')
    expect(row(false)).not.toContain('data-drop')
    expect(row(false)).not.toContain('reorder-grip')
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
    expect(caret).toBeGreaterThan(
      parent.indexOf('class="iii-ui-tree-item__meta"'),
    )

    expect(parent).not.toContain('data-caret-placeholder')

    // A leaf keeps the caret's column empty only when the list has carets.
    expect(row({ caretColumn: true })).toContain(
      '<span aria-hidden="true" class="iii-ui-tree-item__caret" data-caret-placeholder=""></span>',
    )
    expect(row({})).not.toContain('iii-ui-tree-item__caret')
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
      return html.match(/iii-ui-tree-item__meta[^>]*>([^<]+)</)?.[1]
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
      (
        document.querySelector('.iii-ui-tree-item__meta') as HTMLElement
      ).click(),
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

describe('ConversationRow drag into a chat', () => {
  let root: Root | null = null

  afterEach(() => {
    act(() => root?.unmount())
    root = null
    document.body.innerHTML = ''
    vi.unstubAllGlobals()
  })

  function mount() {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    root = createRoot(document.body.appendChild(document.createElement('div')))
    act(() =>
      root?.render(
        <ConversationRow
          conversation={conversation('Mobile chat', { id: 'session-42' })}
          active={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />,
      ),
    )
    return document.querySelector<HTMLElement>(
      '[data-conversation-id="session-42"]',
    ) as HTMLElement
  }

  function dragFrom(element: HTMLElement) {
    const dataTransfer = { effectAllowed: 'uninitialized', setData: vi.fn() }
    const event = new MouseEvent('dragstart', { bubbles: true })
    Object.defineProperty(event, 'dataTransfer', { value: dataTransfer })
    act(() => {
      element.dispatchEvent(event)
    })
    return dataTransfer
  }

  it('carries its id under a type of its own, and no text', () => {
    const { effectAllowed, setData } = dragFrom(mount())
    expect(setData.mock.calls).toEqual([[CHAT_DRAG_MIME, 'session-42']])
    expect(effectAllowed).toBe('copy')
  })

  it('stays put while it is renamed, and leaves the dialog its own drags', () => {
    const row = mount()
    act(() => {
      row.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    })
    expect(row.getAttribute('draggable')).toBe('false')
    const input = document.querySelector<HTMLElement>('[role="dialog"] input')
    expect(input).not.toBeNull()
    expect(dragFrom(input as HTMLElement).setData).not.toHaveBeenCalled()
  })
})

describe('ConversationRow harness mark (chat harnesses D7)', () => {
  afterEach(() => {
    setChatCapabilitiesForTests(null)
    setHarnessCatalogForTests(null)
  })

  function withHarnesses() {
    setChatCapabilitiesForTests({ harnesses: true })
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        {
          id: 'iii',
          name: 'iii',
          description: '',
          worker: 'harness',
          state: 'ready',
          capabilities: {
            model: true,
            effort: true,
            profiles: true,
            attachments: true,
            compact: true,
            stop: true,
            switch_from: false,
            switch_to: false,
            background: false,
          },
        },
      ],
    })
  }

  it('shows no mark on an engine without the harness catalogue', () => {
    expect(renderRow('Plain chat')).not.toContain('data-logo')
  })

  it('shows no harness mark on an iii chat: iii is the default', () => {
    withHarnesses()
    expect(renderRow('Plain chat')).not.toContain('data-logo')
  })

  it('names a profile in the state glyph’s tooltip, with no icon of its own', () => {
    withHarnesses()
    const html = renderRow('Reviewing', {
      agentProfile: { id: 'reviewer', name: 'Reviewer', icon: 'search' },
    })
    expect(html).not.toContain('data-logo')
    expect(html).not.toContain('iii-ui-tree-item__icon')
    expect(html).toContain('title="Idle · Reviewer"')
  })

  it('draws no harness mark on a row: the state leads, the harness is in the tooltip', () => {
    withHarnesses()
    for (const status of [undefined, 'working'] as const) {
      const html = renderRow('Port the parser', {
        harness: 'claude-code',
        status,
      })
      expect(html).not.toContain('data-logo')
      expect(html).toContain('class="dot-matrix"')
      expect(html).toContain('claude-code runs this chat')
    }
  })
})
