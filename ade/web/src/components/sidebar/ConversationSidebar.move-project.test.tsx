// @vitest-environment jsdom
import { act, useMemo, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import { CHAT_LIST_ARRANGEMENT_KEY } from '@/lib/chat-list-arrangement'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import { useGroupActions } from '../chat/use-group-actions'
import { ConversationSidebar } from './ConversationSidebar'
import {
  chat,
  click,
  dialog,
  drag,
  engine,
  grouping,
  line,
  menuOf,
  red,
  row,
  settle,
  until,
  write,
} from './groups/list-test-kit'

const project = (id: string, name: string, folder: string): ChatProject => ({
  id,
  name,
  color: 'teal',
  folders: ['/home/u/work/elsewhere', folder],
  created_at_ms: 0,
  updated_at_ms: 0,
})
const projects = [
  project('acme', 'acme-web', '/home/u/work/acme'),
  project('mobile', 'Mobile', '/home/u/work/phone'),
  project('cafe', 'Café', '/home/u/work/coffee'),
]
const chats = [
  chat('a1', { projectId: 'acme', updatedAt: 9 }),
  chat('a2', { projectId: 'acme', updatedAt: 8 }),
  chat('a2-sub', { projectId: 'acme', parentId: 'a2', status: 'working' }),
  chat('m1', { projectId: 'mobile', updatedAt: 7 }),
  chat('loose', { updatedAt: 6 }),
  chat('r1', { projectId: 'acme', chatGroup: red, updatedAt: 5 }),
]

let root: Root
let host: HTMLElement
let failure: string | null
/** Moves are refused with this. */
let refuses: unknown
/** Moves wait for this. */
let wait: Promise<void> | undefined

function List({ available = true }: { available?: boolean }) {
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
  // As use-conversations does it: at once, and back when it was refused.
  const move = async (id: string, projectId: string) => {
    engine.calls.push(`move ${id} ${projectId}`)
    const before = engine.shown.find((c) => c.id === id)?.projectId
    const put = (to: string | undefined) =>
      engine.show(
        engine.shown.map((c) => (c.id === id ? { ...c, projectId: to } : c)),
      )
    put(projectId)
    await wait
    if (refuses) {
      put(before)
      throw refuses
    }
  }
  return (
    <ConversationSidebar
      conversations={conversations}
      groups={groups}
      chatProjects={projects}
      onMoveToProject={move}
      activeId={null}
      onSelect={vi.fn()}
      onRename={vi.fn()}
      onRemove={vi.fn()}
    />
  )
}
const render = (list: Conversation[] = chats, available = true) => {
  engine.shown = list
  act(() =>
    root.render(
      <TooltipProvider>
        <List available={available} />
      </TooltipProvider>,
    ),
  )
}

const where = (id: string) => engine.shown.find((c) => c.id === id)?.projectId
const header = (id: string) =>
  document.querySelector<HTMLElement>(`[data-chat-project="${id}"]`)
const undo = async () => {
  await act(async () => currentUndo()?.undo())
  await settle()
}
const search = () =>
  dialog()?.querySelector<HTMLInputElement>('input[type="search"]')
const offered = () =>
  [...(dialog()?.querySelectorAll('ul button') ?? [])].map((b) =>
    [...b.childNodes]
      .map((n) => n.textContent)
      .join(' ')
      .trim(),
  )
const ask = async (id: string) => {
  await menuOf(row(id))
  await click(line('Move to project…'))
}
const choose = (name: string, detail = 1) =>
  click(
    [...(dialog()?.querySelectorAll('ul button') ?? [])].find((b) =>
      b.textContent?.includes(name),
    ),
    detail,
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('reduced-motion'),
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  engine.calls = []
  engine.others = []
  engine.refuses = undefined
  refuses = undefined
  wait = undefined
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

/** What a browser gives with a dragged chat: no files. */
const DATA = { types: [], setData: () => {} }

describe('a chat dragged to another project', () => {
  it('goes there from its heading or a chat in it, and comes back', async () => {
    render()
    await drag(row('a1'), row('a2'), header('mobile'))
    expect(engine.calls).toEqual(['move a1 mobile'])
    expect(currentUndo()?.text).toBe('Chat moved to “Mobile”')
    await drag(row('loose'), row('m1'))
    expect(where('loose')).toBe('mobile')
    expect(currentUndo()?.text).toBe('2 chats moved to “Mobile”')
    await undo()
    expect([where('a1'), where('loose')]).toEqual(['acme', 'none'])
  })

  it('leaves its project over the chats without one', async () => {
    render()
    await drag(row('m1'), row('loose'))
    expect(engine.calls).toEqual(['move m1 none'])
    expect(currentUndo()?.text).toBe('Chat taken out of the project')
  })

  it('says over which project it is, and only there', async () => {
    render()
    const heading = header('mobile')?.closest('[data-flip-key]')
    const send = (type: string, el: Element | null) =>
      act(async () => {
        const event = new Event(type, { bubbles: true, cancelable: true })
        Object.assign(event, { dataTransfer: DATA })
        el?.dispatchEvent(event)
        await new Promise((resolve) => setTimeout(resolve, 20))
      })
    await send('dragstart', row('a1'))
    expect(document.querySelector('[data-drop-here]')).toBeNull()
    await send('dragover', header('mobile'))
    expect(heading?.hasAttribute('data-drop-here')).toBe(true)
    await send('dragover', header('acme'))
    expect(document.querySelector('[data-drop-here]')).toBeNull()
    await send('dragend', row('a1'))
    expect(engine.calls).toEqual([])
  })

  it('still changes its place among the chats of its own project', async () => {
    render()
    // Nothing has a height here, so it lands behind the one it is let go on.
    await drag(row('a1'), row('a2'))
    expect(engine.calls).toEqual([])
    const { rowOrder } = JSON.parse(
      localStorage.getItem(CHAT_LIST_ARRANGEMENT_KEY) ?? '{}',
    )
    expect(rowOrder['chat-project:acme']).toEqual(['a2', 'a1'])
  })

  it('leaves its group too, and one undo takes both back', async () => {
    render()
    await drag(row('r1'), header('mobile'))
    expect(engine.shown.find((c) => c.id === 'r1')).toMatchObject({
      projectId: 'mobile',
      chatGroup: undefined,
    })
    expect(currentUndo()?.text).toBe('Chat moved to “Mobile”')
    await undo()
    expect(engine.shown.find((c) => c.id === 'r1')).toMatchObject({
      projectId: 'acme',
      chatGroup: { id: red.id },
    })
    expect(currentUndo()).toBeNull()
  })

  it('only leaves its group over its own project', async () => {
    render()
    await drag(row('r1'), header('acme'))
    expect(engine.calls).toEqual(['assign r1 -'])
  })

  it('works without groups, and not for a sub-agent', async () => {
    render(
      chats.filter((c) => c.id !== 'r1'),
      false,
    )
    await drag(row('a2-sub'), header('mobile'))
    expect(engine.calls).toEqual([])
    await drag(row('a1'), header('mobile'))
    expect(engine.calls).toEqual(['move a1 mobile'])
  })

  it('says that it was not moved, and offers no undo', async () => {
    refuses = {
      error: { code: 'harness/not_found', message: 'project mobile is gone' },
    }
    render()
    await drag(row('a1'), header('mobile'))
    await settle()
    expect(failure).toContain('The chat was not moved: ')
    expect(failure).toContain('project mobile is gone')
    expect(where('a1')).toBe('acme')
    expect(currentUndo()).toBeNull()
  })

  it('stays in its group when it was not moved', async () => {
    refuses = new Error('no')
    render()
    await drag(row('r1'), header('mobile'))
    await settle()
    expect(failure).toBe('The chat was not moved: no')
    expect(engine.calls).toEqual(['move r1 mobile'])
    expect(currentUndo()).toBeNull()
  })

  it('stays in its group when it was taken back meanwhile', async () => {
    let answer = () => {}
    wait = new Promise((resolve) => {
      answer = resolve
    })
    render()
    await drag(row('r1'), header('mobile'))
    await undo()
    await act(async () => answer())
    await settle()
    expect(engine.calls).toEqual(['move r1 mobile', 'move r1 acme'])
  })

  it('goes to a project, but into no group, as a kept side chat', async () => {
    render([
      ...chats,
      chat('side', {
        projectId: 'acme',
        updatedAt: 10,
        sessionMetadata: { side_chat_of: 'gone', side_chat_keep: true },
      }),
    ])
    await drag(row('side'), row('r1'))
    expect(engine.calls).toEqual([])
    await drag(row('side'), header('mobile'))
    expect(engine.calls).toEqual(['move side mobile'])
  })

  it('is forgotten with the next press when nobody heard its end', async () => {
    render()
    await act(async () => {
      for (const [type, el] of [
        ['dragstart', row('a1')],
        ['dragover', header('mobile')],
      ] as const) {
        const event = new Event(type, { bubbles: true, cancelable: true })
        Object.assign(event, { dataTransfer: DATA })
        el?.dispatchEvent(event)
        await new Promise((resolve) => setTimeout(resolve, 20))
      }
    })
    await act(async () => {
      header('mobile')?.dispatchEvent(
        new Event('pointerdown', { bubbles: true }),
      )
    })
    expect(document.querySelector('[data-drop-here]')).toBeNull()
    await act(async () => {
      const event = new Event('drop', { bubbles: true, cancelable: true })
      header('mobile')?.dispatchEvent(
        Object.assign(event, { dataTransfer: DATA }),
      )
    })
    expect(engine.calls).toEqual([])
  })

  it('stays where another device moved it since', async () => {
    render()
    await drag(row('a1'), header('mobile'))
    await act(async () =>
      engine.show(
        engine.shown.map((c) =>
          c.id === 'a1' ? { ...c, projectId: 'cafe' } : c,
        ),
      ),
    )
    await undo()
    expect(where('a1')).toBe('cafe')
    expect(failure).toBe('“a1” stays as it is: it is in “Café” by now.')
  })
})

describe('"Move to project…" in a chat’s menu', () => {
  it('offers the other projects and none, and moves at once', async () => {
    render()
    await ask('a1')
    expect(offered().map((text) => text.split(' ')[0])).toEqual([
      'Mobile',
      'Café',
      'No',
    ])
    await choose('Mobile')
    expect(engine.calls).toEqual(['move a1 mobile'])
    expect(dialog()?.hasAttribute('data-open') ?? false).toBe(false)
    expect(currentUndo()?.text).toBe('Chat moved to “Mobile”')
  })

  it('finds a project by its name without the accent, and by a folder', async () => {
    render()
    await ask('a1')
    await write(search(), 'cafe')
    expect(offered()).toHaveLength(1)
    expect(offered()[0]).toContain('Café')
    // It shows the folder that was found.
    await write(search(), 'phone')
    expect(offered()).toHaveLength(1)
    expect(offered()[0]).toContain('~/work/phone')
    await write(search(), '/home/u/work/phone')
    expect(offered()).toHaveLength(1)
    await write(search(), 'nothing like it')
    expect(offered()).toEqual([])
    expect(dialog()?.textContent).toContain('No matching projects.')
  })

  it('takes the only one left with Enter, and none of several', async () => {
    render()
    await ask('a1')
    const enter = () =>
      act(async () => {
        search()?.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
        )
      })
    await enter()
    await write(search(), 'work')
    await enter()
    expect(engine.calls).toEqual([])
    await write(search(), 'mob')
    await enter()
    await settle()
    expect(engine.calls).toEqual(['move a1 mobile'])
  })

  it('stays open and says why when it was not moved', async () => {
    refuses = new Error('the engine is gone')
    render()
    await ask('a1')
    await choose('Mobile')
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toBe(
      'the engine is gone',
    )
    expect(currentUndo()).toBeNull()
    refuses = undefined
    await choose('Café')
    expect(where('a1')).toBe('cafe')
  })

  it.each([
    ['the keyboard goes on from Undo, once the dialog is gone', 0, true],
    ['a pointer moves no focus there', 1, false],
  ])('%s', async (_, detail, onUndo) => {
    let answer = () => {}
    wait = new Promise((resolve) => {
      answer = resolve
    })
    render()
    await ask('a1')
    search()?.focus()
    await choose('Mobile', detail)
    // Longer than Undo waits before it takes the focus.
    await act(async () => void (await new Promise((r) => setTimeout(r, 40))))
    expect(dialog()?.contains(document.activeElement)).toBe(true)
    await act(async () => answer())
    await until(() => !dialog())
    await act(async () => void (await new Promise((r) => setTimeout(r, 80))))
    expect(document.activeElement?.textContent === 'Undo').toBe(onUndo)
  })

  it('leaves out an archived project', async () => {
    localStorage.setItem(
      CHAT_LIST_ARRANGEMENT_KEY,
      JSON.stringify({ archivedGroups: ['chat-project:mobile'] }),
    )
    render()
    await ask('a1')
    expect(offered().some((text) => text.includes('Mobile'))).toBe(false)
    expect(offered().some((text) => text.includes('Café'))).toBe(true)
  })

  it('is not there for a sub-agent', async () => {
    render()
    await menuOf(row('a2-sub'))
    expect(line('Pin')).toBeDefined()
    expect(line('Move to project')).toBeUndefined()
  })
})
