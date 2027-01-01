// @vitest-environment jsdom
import { act, useMemo, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { PINNED_CONVERSATIONS_KEY } from '@/lib/pinned-conversations'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { useGroupActions } from '../chat/use-group-actions'
import { ConversationSidebar } from './ConversationSidebar'
import {
  blue,
  button,
  chat,
  click,
  dialog,
  drag,
  engine,
  group,
  grouping,
  heading,
  ids,
  line,
  menuOf,
  nameField,
  outline,
  red,
  row,
  settle,
  until,
  write,
} from './groups/list-test-kit'

let root: Root
let host: HTMLElement
let failure: string | null
let newChats: [string, string | undefined][]
let snoozed: [readonly string[], object][]
/** Nothing that hovers: a phone or a tablet. */
let finger: boolean

function List({
  available,
  activeId,
  snooze,
}: {
  available: boolean
  activeId: string | null
  snooze: boolean
}) {
  const [conversations, setConversations] = useState(engine.shown)
  engine.show = (next) => {
    engine.shown = next
    setConversations(next)
  }
  failure = useListFailure()
  const groups = useGroupActions(
    useMemo(() => ({ ...grouping, available }), [available]),
    conversations,
  )
  return (
    <ConversationSidebar
      conversations={conversations}
      groups={groups}
      snooze={
        snooze
          ? {
              available: true,
              snooze: (ids, to) => snoozed.push([ids, to]),
              wake: vi.fn(),
            }
          : undefined
      }
      onCreateInGroup={(to, folder) => newChats.push([to.name, folder])}
      activeId={activeId}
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
  engine.shown = conversations
  act(() =>
    root.render(
      <TooltipProvider>
        <List available activeId={null} snooze={false} {...options} />
      </TooltipProvider>,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  finger = false
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('reduced-motion') || finger,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  engine.calls = []
  newChats = []
  snoozed = []
  engine.others = []
  engine.refuses = undefined
  engine.refusesJoin = undefined
  engine.wait = undefined
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => {
    while (currentUndo()) currentUndo()?.undo()
    root.unmount()
    tellListFailure(null)
  })
  host.remove()
  localStorage.clear()
  vi.unstubAllGlobals()
})

describe('groups in the list', () => {
  const chats = [
    chat('plain'),
    chat('b1', { chatGroup: blue }),
    chat('r1', { chatGroup: red, workingDir: '/work/x' }),
    chat('sub', { parentId: 'r1', status: 'working' }),
    chat('r2', { chatGroup: red, workingDir: '/work/y' }),
  ]

  it.each(['none', 'recent', 'project', 'harness'])(
    'lead every grouping, each chat once: %s',
    (grouping) => {
      localStorage.setItem('iii-chat-grouping-chosen', '1')
      localStorage.setItem('iii-chat-list-view', JSON.stringify({ grouping }))
      render(chats)
      expect(outline().slice(0, 6)).toEqual([
        '[Red2]',
        'r1',
        'sub',
        'r2',
        '[Blue1]',
        'b1',
      ])
      expect(ids().filter((id) => id === 'plain')).toHaveLength(1)
      expect(ids()).toHaveLength(5)
    },
  )

  it('hold still while their chats work and finish', () => {
    render(chats)
    act(() =>
      engine.show(
        engine.shown.map((c) =>
          c.id === 'b1' ? { ...c, status: 'working', updatedAt: 99 } : c,
        ),
      ),
    )
    expect(outline()[0]).toBe('[Red2]')
  })

  it('show folded what is most urgent, and the open chat', async () => {
    const asks = chats.map((c) =>
      c.id === 'r2' ? { ...c, needsYou: 'question' as const } : c,
    )
    render(asks, { activeId: 'r2' })
    await click(heading('Red')?.querySelector('button'))
    expect(outline().slice(0, 2)).toEqual(['[RedInput]', 'r2'])
    act(() => engine.show(chats))
    // Its sub-agent works.
    expect(outline()[0]).toBe('[RedWorking]')
    act(() => engine.show(chats.filter((c) => c.id !== 'sub')))
    expect(outline()[0]).toBe('[Red2]')
  })

  it('stand under Pinned with one pinned chat, but for those that sleep', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["b1","plain"]')
    const sleeps = chat('b2', { chatGroup: blue, snoozed: { at: 1 } })
    render([...chats, sleeps], { snooze: true })
    expect(outline()).toEqual([
      '[Pinned2]',
      'plain',
      '[Blue1]',
      'b1',
      '[Red2]',
      'r1',
      'sub',
      'r2',
      '[Snoozed1]',
    ])
    await click(host.querySelector('.conversation-group-header'))
    expect(outline().slice(0, 2)).toEqual(['[Pinned2]', '[Red2]'])
  })

  it('come out of a folded Pinned when one of their chats needs the person', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["b1"]')
    const with2 = (extra: Partial<Conversation>) => [
      ...chats,
      chat('b2', { chatGroup: blue, ...extra }),
    ]
    render(with2({ status: 'working' }))
    await click(host.querySelector('.conversation-group-header'))
    expect(outline().slice(0, 2)).toEqual(['[Pinned2]', '[Red2]'])
    act(() => engine.show(with2({ needsYou: 'action' })))
    expect(outline().slice(0, 2)).toEqual(['[Pinned2]', '[BlueNeeds you]'])
    act(() => engine.show(with2({ needsYou: 'approval' })))
    expect(outline().slice(0, 2)).toEqual(['[Pinned2]', '[BlueApproval]'])
    const button = () => heading('Blue')?.querySelector('button')
    expect(button()?.getAttribute('aria-expanded')).toBe('false')
    // It opens Pinned, where the group stands.
    await click(button())
    expect(outline().slice(0, 4)).toEqual(['[Pinned2]', '[Blue2]', 'b1', 'b2'])
    expect(button()?.getAttribute('aria-expanded')).toBe('true')
  })

  it('stand folded under a folded Pinned with the open chat', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["b1"]')
    render([...chats, chat('b2', { chatGroup: blue })], { activeId: 'b2' })
    await click(host.querySelector('.conversation-group-header'))
    expect(outline().slice(0, 3)).toEqual(['[Pinned2]', '[Blue2]', 'b2'])
    expect(
      heading('Blue')?.querySelector('button')?.getAttribute('aria-expanded'),
    ).toBe('false')
  })

  it('are nowhere on an engine without them', async () => {
    render([chat('a')], { available: false })
    await menuOf(row('a'))
    expect(line('Add to group')).toBeUndefined()
    expect(row('a')?.getAttribute('draggable')).toBeNull()
  })
})

describe('into a group and out of it', () => {
  it('by a name, which makes one', async () => {
    render([chat('a'), chat('r', { chatGroup: red })])
    await menuOf(row('a'))
    await click(line('Add to group…'))
    expect(button('Create group')?.disabled).toBe(true)
    await write(nameField(), ' Next up ')
    await click(button('Create group'))
    expect(engine.calls).toEqual(['save Next up a'])
    // On top, as a new one is.
    expect(outline().slice(0, 2)).toEqual(['[Next up1]', 'a'])
    expect(dialog()).toBeNull()
  })

  it('by the name of one there is, whatever the capitals', async () => {
    engine.others = [group('Old', 5)]
    render([chat('a'), chat('r', { chatGroup: red })])
    await menuOf(row('a'))
    await click(line('Add to group…'))
    await write(nameField(), 'RED')
    await click(button('Add to group'))
    expect(engine.calls).toEqual(['assign a Red'])
    await menuOf(row('a'))
    await click(line('Move to group…'))
    // Not the one it is in; one with only archived chats is there as well.
    expect(dialog()?.textContent).toContain('Old')
    expect(dialog()?.textContent).not.toContain('Red')
    await write(nameField(), 'old')
    await click(button('Move to group'))
    // Made only if it were gone; it is there, and joined as it is.
    expect(engine.calls.slice(1)).toEqual(['save Old a', 'assign a Old'])
  })

  it('stays open with the reason when the engine refuses', async () => {
    engine.refuses = new Error('a name on one line')
    render([chat('a')])
    await menuOf(row('a'))
    await click(line('Add to group…'))
    await write(nameField(), 'New')
    await click(button('Create group'))
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toBe(
      'A name on one line.',
    )
    expect(currentUndo()).toBeNull()
  })

  it('brings a group back that ended the moment before', async () => {
    engine.refusesJoin = { code: 'session/not_found', message: 'gone' }
    render([chat('a'), chat('r', { chatGroup: red })])
    await menuOf(row('a'))
    await click(line('Add to group…'))
    await write(nameField(), 'Red')
    await click(button('Add to group'))
    expect(engine.calls).toEqual(['assign a Red', 'save Red a'])
    expect(dialog()).toBeNull()
  })

  it.each([
    ['the keyboard goes on from Undo, once the dialog is gone', 0, true],
    ['a pointer moves no focus there', 1, false],
  ])('%s', async (_, detail, onUndo) => {
    let done = () => {}
    engine.wait = new Promise((resolve) => {
      done = resolve
    })
    render([chat('a'), chat('r', { chatGroup: red })])
    await menuOf(row('a'))
    await click(line('Add to group…'))
    await write(nameField(), 'Red')
    nameField()?.focus()
    await click(button('Add to group'), detail)
    // Longer than Undo waits before it takes the focus.
    await act(async () => void (await new Promise((r) => setTimeout(r, 40))))
    // The engine hasn't answered: the dialog keeps the focus.
    expect(dialog()?.contains(document.activeElement)).toBe(true)
    await act(async () => done())
    await until(() => !dialog())
    expect(dialog()).toBeNull()
    expect(currentUndo()).not.toBeNull()
    await act(async () => void (await new Promise((r) => setTimeout(r, 80))))
    expect(document.activeElement?.textContent === 'Undo').toBe(onUndo)
  })

  it('by the menu, with an undo that brings the ended group back whole', async () => {
    const whole = group('Red', 7, { icon: 'R', color: 'rose' })
    render([chat('a', { chatGroup: whole }), chat('b')])
    await menuOf(row('a'))
    await click(line('Remove from group'))
    expect(heading('Red')).toBeUndefined()
    await act(async () => currentUndo()?.undo())
    expect(engine.calls).toEqual(['assign a -', 'save Red a'])
    expect(engine.shown[0].chatGroup).toEqual(whole)
  })

  it('by drag, onto the heading or between its chats, and out anywhere else', async () => {
    render([
      chat('a'),
      chat('b'),
      chat('r', { chatGroup: red }),
      chat('l', { chatGroup: blue }),
    ])
    await drag(row('a'), heading('Red') ?? null)
    expect(engine.calls).toEqual(['assign a Red'])
    await drag(row('b'), row('r'))
    expect(engine.calls.at(-1)).toBe('assign b Red')
    // Within its own group nothing happens.
    await drag(row('b'), row('r'))
    expect(engine.calls).toHaveLength(2)
    await drag(row('b'), row('l'))
    expect(engine.calls.at(-1)).toBe('assign b Blue')
    await act(async () => engine.show([...engine.shown, chat('plain')]))
    await drag(row('b'), row('plain'))
    expect(engine.calls.at(-1)).toBe('assign b -')
  })

  it('by drag, and not out of it in the gap between two of its chats', async () => {
    render([
      chat('r1', { chatGroup: red }),
      chat('r2', { chatGroup: red }),
      chat('l', { chatGroup: blue }),
      chat('a'),
    ])
    const at = (el: Element | null | undefined) =>
      el?.closest('[data-flip-key]') ?? null
    let around: (Element | null)[] = []
    document.elementFromPoint = vi.fn(
      () =>
        around[
          Number(
            vi.mocked(document.elementFromPoint).mock.calls.length % 2 === 0,
          )
        ],
    )
    const tree = host.querySelector('.conversation-tree')
    around = [at(row('r1')), at(row('r2'))]
    await drag(row('r1'), row('r2'), tree)
    expect(engine.calls).toEqual([])
    // At the end of a part what held before still does.
    around = [at(row('r2')), at(heading('Blue'))]
    await drag(row('r1'), heading('Blue') ?? null, tree)
    expect(engine.calls).toEqual(['assign r1 Blue'])
    // Below everything is outside.
    around = [at(row('a')), null]
    await drag(row('r1'), tree)
    expect(engine.calls.at(-1)).toBe('assign r1 -')
  })

  it('by drag only where there is a group, and never by finger', async () => {
    const drags = (title: string) => row(title)?.getAttribute('draggable')
    render([chat('a')])
    expect(drags('a')).toBeNull()
    act(() => engine.show([chat('a'), chat('r', { chatGroup: red })]))
    expect(drags('a')).toBe('true')
    act(() => root.unmount())
    root = createRoot(host)
    finger = true
    render([
      chat('a'),
      chat('r', { chatGroup: red }),
      chat('b', { chatGroup: blue }),
    ])
    expect(drags('a')).toBeNull()
    expect(heading('Red')?.getAttribute('draggable')).toBeNull()
  })

  it('moves no pin when a pinned chat is dropped on a group', async () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["a","b"]')
    render([chat('a'), chat('b'), chat('r', { chatGroup: red })])
    await drag(row('a'), row('b'), heading('Red') ?? null)
    expect(engine.calls).toEqual(['assign a Red'])
    expect(localStorage.getItem(PINNED_CONVERSATIONS_KEY)).toBe('["a","b"]')
  })

  it('is nothing for a sub-agent or a side chat by itself', async () => {
    render([chat('alone', { parentId: 'far' })])
    await menuOf(row('alone'))
    expect(line('Add to group')).toBeUndefined()
  })
})

describe('the heading’s menu', () => {
  const two = [
    chat('r1', { chatGroup: red, workingDir: '/work/x' }),
    chat('r2', { chatGroup: red, workingDir: '/work/x/' }),
    chat('b1', { chatGroup: blue }),
  ]

  it('ungroups, and brings all of them back', async () => {
    render(two)
    await menuOf(heading('Red'))
    await click(line('Ungroup'))
    expect(outline().slice(0, 2)).toEqual(['[Blue1]', 'b1'])
    expect(currentUndo()?.text).toBe('“Red” ungrouped')
    await act(async () => currentUndo()?.undo())
    expect(engine.calls).toEqual(['remove Red', 'save Red r1,r2'])
    expect(outline()[0]).toBe('[Red2]')
  })

  it('pins its chats together, and takes that back as one', async () => {
    render(two)
    await menuOf(heading('Blue'))
    await click(line('Pin group'))
    expect(outline().slice(0, 3)).toEqual(['[Pinned1]', '[Blue1]', 'b1'])
    await menuOf(heading('Red'))
    await click(line('Pin group'))
    expect(outline()[0]).toBe('[Pinned3]')
    await menuOf(heading('Red'))
    await click(line('Unpin group'))
    expect(outline()[0]).toBe('[Pinned1]')
    await act(async () => currentUndo()?.undo())
    expect(outline()[0]).toBe('[Pinned3]')
  })

  it('snoozes the chats under it', async () => {
    render(two, { snooze: true })
    await menuOf(heading('Red'))
    await click(line('Snooze group'))
    await act(async () => void (await new Promise((r) => setTimeout(r, 250))))
    await click(line('Indefinitely'))
    expect(snoozed).toEqual([[['r1', 'r2'], {}]])
  })

  it('snoozes and pins the ones out of sight too, but none that is settled', async () => {
    const sleeps = chat('r3', { chatGroup: red, snoozed: { at: 1 } })
    const done = chat('r4', { chatGroup: red, settled: { at: 1 } })
    const child = chat('r5', { chatGroup: red, parentId: 'r1' })
    render([...two, sleeps, done, child], { snooze: true })
    await menuOf(heading('Red'))
    await click(line('Snooze group'))
    await act(async () => void (await new Promise((r) => setTimeout(r, 250))))
    await click(line('Indefinitely'))
    expect(snoozed).toEqual([[['r1', 'r2', 'r3'], {}]])
    await menuOf(heading('Red'))
    await click(line('Pin group'))
    const pinned = () =>
      JSON.parse(localStorage.getItem(PINNED_CONVERSATIONS_KEY) ?? '[]').sort()
    expect(pinned()).toEqual(['r1', 'r2', 'r3'])
    await menuOf(heading('Red'))
    await click(line('Unpin group'))
    expect(pinned()).toEqual([])
  })

  it('archives what it can, and names the rest', async () => {
    const archive = {
      available: true,
      chats: [],
      below: [],
      hasMore: false,
      loading: false,
      failed: false,
      load: vi.fn(),
      set: vi.fn(async () => ({ archived: true })),
      bringBack: vi.fn(),
    }
    engine.shown = [two[0], { ...two[1], status: 'working' }]
    function Plain() {
      failure = useListFailure()
      return (
        <ConversationSidebar
          conversations={engine.shown}
          archive={archive as never}
          groups={useGroupActions(grouping, engine.shown)}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      )
    }
    act(() =>
      root.render(
        <TooltipProvider>
          <Plain />
        </TooltipProvider>,
      ),
    )
    await menuOf(heading('Red'))
    await click(line('Archive group'))
    expect(archive.set.mock.calls).toEqual([['r1', true]])
    expect(failure).toBe('Not archived: “r2” still works')
    archive.set.mockResolvedValue({
      archived: false,
      error: new Error('offline'),
    } as never)
    await menuOf(heading('Red'))
    await click(line('Archive group'))
    expect(failure).toBe('Not archived: “r2” still works, “r1” (offline)')
  })

  it('starts a chat in the folder they share, or asks which', async () => {
    render(two)
    await menuOf(heading('Red'))
    await click(line('New chat in group'))
    expect(newChats).toEqual([['Red', '/work/x']])
    act(() => engine.show([two[0], { ...two[1], workingDir: '/work/y' }]))
    await menuOf(heading('Red'))
    await click(line('New chat in group'))
    await act(async () => void (await new Promise((r) => setTimeout(r, 250))))
    await click(line('y'))
    expect(newChats.at(-1)).toEqual(['Red', '/work/y'])
  })

  it('moves the group, by menu, keyboard and drag', async () => {
    render(two)
    await menuOf(heading('Red'))
    await click(line('Move down'))
    expect(outline()[0]).toBe('[Blue1]')
    await act(async () => {
      heading('Red')
        ?.querySelector('button')
        ?.dispatchEvent(
          new KeyboardEvent('keydown', {
            key: 'ArrowUp',
            altKey: true,
            bubbles: true,
          }),
        )
    })
    await settle()
    expect(outline()[0]).toBe('[Red2]')
    expect(engine.calls).toEqual(['save Red', 'save Red'])
    await drag(heading('Red') ?? null, heading('Blue') ?? null)
    expect(outline()[0]).toBe('[Blue1]')
  })

  it('shows the new place at once, with the pointer still in the list', async () => {
    render(two)
    act(() => {
      row('b1')?.dispatchEvent(new MouseEvent('pointermove', { bubbles: true }))
    })
    await menuOf(heading('Red'))
    await click(line('Move down'))
    expect(outline()[0]).toBe('[Blue1]')
  })
})

describe('editing a group', () => {
  const edit = async (chats: Conversation[]) => {
    render(chats)
    await menuOf(heading('Red'))
    await click(line('Edit group'))
  }

  it('changes name, icon and colour in one call', async () => {
    await edit([chat('r', { chatGroup: red })])
    await write(nameField(), 'Ruby')
    await write(dialog()?.querySelectorAll<HTMLInputElement>('input')[1], 'abc')
    expect(button('Save')?.disabled).toBe(true)
    await write(dialog()?.querySelectorAll<HTMLInputElement>('input')[1], 'rb')
    await click(dialog()?.querySelector('[aria-label="Rose"]'))
    await click(button('Save'))
    expect(engine.calls).toEqual(['save Ruby'])
    expect(engine.shown[0].chatGroup).toEqual({
      id: 'Red',
      name: 'Ruby',
      icon: 'RB',
      color: 'rose',
      position: 1,
      revision: 2,
    })
    expect(
      heading('Ruby')?.querySelector('[data-group-color]')?.textContent,
    ).toBe('RB')
  })

  it('refuses the name of another group', async () => {
    await edit([chat('r', { chatGroup: red }), chat('b', { chatGroup: blue })])
    await write(nameField(), 'blue')
    await click(button('Save'))
    expect(engine.calls).toEqual([])
    expect(dialog()?.textContent).toContain('already a group with this name')
  })

  it('shows what another device made of it, and loses nothing', async () => {
    await edit([chat('r', { chatGroup: red })])
    await write(nameField(), 'Mine')
    const theirs = { ...red, name: 'Theirs', revision: 2 }
    act(() => engine.show([chat('r', { chatGroup: theirs })]))
    await click(button('Save'))
    expect(engine.calls).toEqual([])
    expect(dialog()?.textContent).toContain('it is “Theirs” now')
    expect(nameField()?.value).toBe('Mine')
    await click(button('Save'))
    expect(engine.calls).toEqual(['save Mine'])
    expect(engine.shown[0].chatGroup?.revision).toBe(3)
  })

  it('says so when the engine knew before the list did', async () => {
    await edit([chat('r', { chatGroup: red })])
    await write(nameField(), 'Mine')
    engine.others = [{ ...red, name: 'Theirs', revision: 2 }]
    await click(button('Save'))
    expect(engine.calls).toEqual(['save Mine'])
    expect(dialog()?.textContent).toContain('it is “Theirs” now')
    expect(nameField()?.value).toBe('Mine')
    await click(button('Save'))
    expect(engine.shown[0].chatGroup).toMatchObject({
      name: 'Mine',
      revision: 3,
    })
    expect(dialog()).toBeNull()
  })

  it('says that the group is gone, and keeps what was typed', async () => {
    await edit([chat('r', { chatGroup: red })])
    await write(nameField(), 'Mine')
    act(() => engine.show([chat('r')]))
    await click(button('Save'))
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toContain(
      '“Red” is gone',
    )
    expect(nameField()?.value).toBe('Mine')
    expect(engine.shown[0].chatGroup).toBeUndefined()
  })
})
