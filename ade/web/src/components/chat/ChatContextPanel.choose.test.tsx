// @vitest-environment jsdom

import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resetFoldedGroups } from '@/lib/context-groups'
import { registerExtContextSection } from '@/lib/ui-slots'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () =>
    Promise.resolve({
      call: (fn: string, payload: { args?: string[] }) => {
        if (fn === 'ade::context::list') return Promise.resolve({ items: [] })
        if (fn !== 'shell::exec') return Promise.reject(new Error(fn))
        const stdout = payload.args?.includes('status')
          ? '## feat/x...origin/feat/x\n M a.ts\n'
          : ''
        return Promise.resolve({ exit_code: 0, stdout })
      },
    }),
}))

import { ChatContextPanel } from './ChatContextPanel'
import {
  type ChoosingSections,
  ContextSectionsMenu,
} from './ContextSectionsMenu'

let root: Root | null = null
let view: HTMLElement

function Panel({ conversation }: { conversation: Conversation }) {
  const [choosing, setChoosing] = useState<ChoosingSections | null>(null)
  const [empty, setEmpty] = useState<ReadonlySet<string>>(new Set())
  return (
    <TooltipProvider delay={0}>
      <ContextSectionsMenu
        phone={false}
        open={choosing !== null}
        at={choosing?.at}
        empty={empty}
        onOpenChange={(open) => setChoosing(open ? {} : null)}
      />
      <ChatContextPanel
        conversation={conversation}
        conversations={[conversation]}
        connectionState="connected"
        observers={[]}
        onDisposeObserver={() => {}}
        onOpenConversation={() => {}}
        shellAvailable
        githubAvailable={false}
        onChooseSections={(at) => setChoosing({ at })}
        onEmptySections={setEmpty}
      />
    </TooltipProvider>
  )
}

async function render(extra: Partial<Conversation> = {}) {
  view = document.body.appendChild(document.createElement('div'))
  root = createRoot(view)
  const conversation: Conversation = {
    id: 'main',
    title: 'main',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  }
  await act(async () => root?.render(<Panel conversation={conversation} />))
  for (let i = 0; i < 3; i += 1)
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
}

const list = () => document.querySelector('ul[aria-label^="Sections"]')
/** The label of each item in the open list, with what it says beside it. */
const items = () =>
  [...(list()?.querySelectorAll('label') ?? [])].map((el) =>
    [...el.querySelectorAll('span')]
      .filter((span) => span.childElementCount === 0 && span.textContent)
      .map((span) => span.textContent)
      .join(' · '),
  )
const box = (label: string) =>
  [...(list()?.querySelectorAll('label') ?? [])]
    .find((el) => el.textContent?.startsWith(label))
    ?.querySelector('input') as HTMLInputElement
const row = (name: string) =>
  [...view.querySelectorAll('button')].find(
    (el) => (el.getAttribute('aria-label') ?? el.textContent)?.trim() === name,
  )
/** True when the browser's own menu stays. */
const rightClick = (target: Element | null | undefined) => {
  const event = new MouseEvent('contextmenu', {
    bubbles: true,
    cancelable: true,
    clientX: 40,
    clientY: 60,
  })
  act(() => void target?.dispatchEvent(event))
  return !event.defaultPrevented
}
const hide = (...ids: string[]) =>
  window.localStorage.setItem('iii-context-hidden', JSON.stringify(ids))

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
})

afterEach(() => {
  act(() => root?.unmount())
  document.body.innerHTML = ''
})

describe('choosing what the Context panel shows', () => {
  it('opens the list with a right-click and hides a single row', async () => {
    await render({ workingDir: '/work/repo' })
    expect(rightClick(row('Branch feat/x'))).toBe(false)
    act(() => box('Branch').click())
    expect(row('Branch feat/x')).toBeUndefined()
    expect(row('Folder /work/repo')).toBeDefined()
    act(() => box('Branch').click())
    expect(row('Branch feat/x')).toBeDefined()
  })

  it("keeps the browser's menu on links, fields and selected text", async () => {
    const dispose = registerExtContextSection({
      id: 'notes',
      title: 'Notes',
      scope: 'notes',
      path: 'notes/ui.js',
      render: () => (
        <p>
          <a href="https://example.com">docs</a>
          <input aria-label="Note" />
          plain
        </p>
      ),
    })
    try {
      await render()
      expect(rightClick(view.querySelector('a[href]'))).toBe(true)
      expect(rightClick(view.querySelector('input'))).toBe(true)
      const text = view.querySelector('p') as HTMLElement
      window.getSelection()?.selectAllChildren(text)
      expect(rightClick(text)).toBe(true)
      expect(list()).toBeNull()
      window.getSelection()?.removeAllRanges()
      expect(rightClick(text)).toBe(false)
      expect(list()).not.toBeNull()
      // A popup's events come here through React: it isn't the panel.
      expect(rightClick(list())).toBe(true)
    } finally {
      dispose()
    }
  })

  it("renders a worker's section that is off at first only once it is ticked", async () => {
    const rendered = vi.fn(() => <p>34%</p>)
    const dispose = registerExtContextSection({
      id: 'system-machine',
      title: 'Machine',
      scope: 'system',
      path: 'system/page.js',
      offAtFirst: true,
      render: rendered,
    })
    const shown = () => view.querySelector('section[aria-label="Machine"]')
    try {
      await render({ workingDir: '/work/repo' })
      expect(shown()).toBeNull()
      expect(rendered).not.toHaveBeenCalled()
      rightClick(row('Folder /work/repo'))
      expect(box('Machine').checked).toBe(false)
      act(() => box('Machine').click())
      expect(shown()?.textContent).toContain('34%')
      act(() => box('Machine').click())
      expect(shown()).toBeNull()
      // The usual state again: nothing is kept of it.
      expect(window.localStorage.getItem('iii-context-shown')).toBe('[]')
      expect(window.localStorage.getItem('iii-context-hidden')).toBeNull()
      // An older console, which showed it, kept that it was hidden.
      hide('system-machine')
      act(() => resetFoldedGroups())
      act(() => box('Machine').click())
      expect(shown()?.textContent).toContain('34%')
    } finally {
      dispose()
    }
  })

  it('says in the list which items are empty', async () => {
    await render({ workingDir: '/work/repo' })
    rightClick(row('Folder /work/repo'))
    expect(items()).toEqual(
      expect.arrayContaining([
        'Links · empty',
        'Tracking · empty',
        'Project',
        'Folder',
        'Branch',
        'Changed files',
        'Create pull request · empty',
        'Changes',
      ]),
    )
  })

  it("keeps a worker's section empty in the list while it is hidden", async () => {
    let report: (summary: { empty: boolean }) => void = () => {}
    const dispose = registerExtContextSection({
      id: 'notes',
      title: 'Notes',
      scope: 'notes',
      path: 'notes/ui.js',
      render: ({ setSummary }) => {
        report = setSummary
        return <p>no notes</p>
      },
    })
    try {
      await render({ workingDir: '/work/repo' })
      act(() => report({ empty: true }))
      rightClick(row('Folder /work/repo'))
      expect(items()).toContain('Notes · empty')
      act(() => box('Notes').click())
      expect(items()).toContain('Notes · empty')
      act(() => box('Notes').click())
      act(() => report({ empty: false }))
      expect(items()).toContain('Notes')
    } finally {
      dispose()
    }
  })

  it('leaves one line when everything is hidden, which opens the list', async () => {
    hide(
      ...['checklists', 'subagents', 'prs', 'links', 'attachments', 'images'],
      ...['tracking', 'changes', 'tickets', 'observers'],
      ...['project:folder', 'project:branch', 'project:changes'],
      'project:create-pr',
    )
    await render({ workingDir: '/work/repo' })
    expect(view.querySelectorAll('section')).toHaveLength(0)
    expect(view.textContent).not.toContain('Nothing gathered yet')
    act(() => row('Choose what to show')?.click())
    act(() => box('Folder').click())
    expect(row('Folder /work/repo')).toBeDefined()
    expect(row('Choose what to show')).toBeUndefined()
  })

  it('never says that nothing was gathered above something', async () => {
    await render({ workingDir: '/work/repo' })
    expect(view.textContent).not.toContain('Nothing gathered yet')
    act(() => root?.unmount())
    view.remove()
    hide('project')
    resetFoldedGroups()
    // Changes is hidden from nobody and has a file.
    await render({ workingDir: '/work/repo' })
    expect(view.textContent).not.toContain('Nothing gathered yet')
    act(() => root?.unmount())
    view.remove()
    await render()
    expect(view.textContent).toContain('Nothing gathered yet')
  })

  it('follows another tab at once', async () => {
    await render({ workingDir: '/work/repo' })
    hide('project:branch')
    act(
      () =>
        void window.dispatchEvent(
          new StorageEvent('storage', { key: 'iii-context-hidden' }),
        ),
    )
    expect(row('Branch feat/x')).toBeUndefined()
    expect(row('Folder /work/repo')).toBeDefined()
  })

  it('keeps what was hidden and sorted before rows could be chosen', async () => {
    window.localStorage.setItem(
      'iii-context-order',
      JSON.stringify(['changes', 'project', 'tracking']),
    )
    hide('links', 'project')
    await render({ workingDir: '/work/repo' })
    expect(
      [...view.querySelectorAll('section')].map((el) =>
        el.getAttribute('aria-label'),
      ),
    ).toEqual(['Changes', 'Tracking'])
    rightClick(view.querySelector('section'))
    expect(box('Project').checked).toBe(false)
    expect(box('Links').checked).toBe(false)
  })
})
