// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { shortcutClaimReason } from '@/lib/keybindings/registry'
import { tellListFailure } from '@/lib/list-failure'
import { currentUndo } from '@/lib/undo-offers'
import type { Conversation } from '@/types/chat'
import type { PageCommand } from '@/types/injectable-ui'
import { archive, button, chat, click } from './archive-list-kit'
import { ConversationSidebar } from './ConversationSidebar'
import { ARCHIVE_KEY, keyLabel, PIN_KEY } from './use-list-commands'

let root: Root
let host: HTMLElement
let offered: readonly PageCommand[]
const commands = {
  register: (added: readonly PageCommand[]) => {
    offered = [...offered, ...added]
    return () => {
      offered = offered.filter((command) => !added.includes(command))
    }
  },
}
const set = vi.fn(async (_id: string, archived: boolean) => ({ archived }))
const render = (
  conversations: Conversation[],
  activeId: string,
  chats = [] as Conversation[],
) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          archive={{ ...archive, set, chats }}
          commands={commands}
          activeId={activeId}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
const names = () =>
  offered.filter((c) => c.enabled?.() ?? true).map((c) => c.title)
/** What the key does: the first command of it that is enabled. */
const press = (key: typeof PIN_KEY) =>
  act(async () =>
    offered.find((c) => c.shortcut === key && c.enabled?.())?.run(),
  )
const pins = () => JSON.parse(localStorage.getItem('iii-chat-pinned') ?? '[]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  set.mockClear()
  offered = []
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => {
    root.unmount()
    tellListFailure(null)
  })
  while (currentUndo()) currentUndo()?.undo()
  host.remove()
})

it('takes no key of the console, nor one it knows to be a browser’s', () => {
  for (const key of [ARCHIVE_KEY, PIN_KEY])
    for (const platform of ['mac', 'other'] as const)
      expect(shortcutClaimReason(key[platform][0], platform)).toBeNull()
  expect(keyLabel(PIN_KEY, 'mac')).toBe('⌃⌘P')
  expect(keyLabel(PIN_KEY, 'other')).toBe('alt+shift+P')
})

it('pins and unpins the open chat', async () => {
  await render([chat('a'), chat('b')], 'a')
  expect(names()).toEqual(['Archive chat', 'Pin chat'])
  await press(PIN_KEY)
  expect(pins()).toEqual(['a'])
  expect(names()).toEqual(['Archive chat', 'Unpin chat'])
  await press(PIN_KEY)
  expect(pins()).toEqual([])
})

it('archives the open chat, and brings one back that is archived', async () => {
  await render([chat('a'), chat('b')], 'a')
  await press(ARCHIVE_KEY)
  expect(set).toHaveBeenLastCalledWith('a', true)
  await render([chat('b')], 'a', [chat('a')])
  expect(names()).toEqual(['Unarchive chat'])
  await press(ARCHIVE_KEY)
  expect(set).toHaveBeenLastCalledWith('a', false)
})

it('brings back an archived chat that works by now', async () => {
  await render([chat('b')], 'a', [chat('a', { status: 'working' })])
  await press(ARCHIVE_KEY)
  expect(set).toHaveBeenLastCalledWith('a', false)
  expect(host.textContent).not.toContain('Not archived')
})

it('pins no chat of an archived project, as its row does not', async () => {
  localStorage.setItem(
    'iii-chat-arrangement',
    JSON.stringify({ archivedGroups: ['project:/work/old'] }),
  )
  await render([chat('a', { workingDir: '/work/old' }), chat('b')], 'a')
  expect(names()).toEqual(['Archive chat'])
})

it('asks before it archives one that waits, and says that one works', async () => {
  await render([chat('a', { needsYou: 'question' }), chat('b')], 'a')
  await press(ARCHIVE_KEY)
  expect(set).not.toHaveBeenCalled()
  await click(
    button(
      'Archive',
      document.querySelector('[role="alertdialog"]') ?? document,
    ),
  )
  expect(set).toHaveBeenLastCalledWith('a', true)
  set.mockClear()
  await render([chat('a', { status: 'working' }), chat('b')], 'a')
  await press(ARCHIVE_KEY)
  expect(set).not.toHaveBeenCalled()
  expect(host.textContent).toContain('Not archived: “a” still works')
})

it('offers neither for a sub-agent, and none once the list is gone', async () => {
  await render(
    [chat('a'), chat('a-1', { parentId: 'a', status: 'working' })],
    'a-1',
  )
  expect(names()).toEqual([])
  await act(async () => {
    host
      .querySelector('[data-conversation-id="a-1"]')
      ?.dispatchEvent(
        new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
      )
  })
  const menu = document.querySelector('[role="menu"]')?.textContent
  expect(menu).toContain('Pin')
  expect(menu).not.toContain(keyLabel(PIN_KEY))
  await act(async () => root.unmount())
  expect(offered).toEqual([])
  root = createRoot(host)
})

it('shows the keys in the menu of the open chat alone', async () => {
  await render([chat('a'), chat('b')], 'a')
  const menuOf = async (id: string) => {
    await act(async () => {
      host
        .querySelector(`[data-conversation-id="${id}"]`)
        ?.dispatchEvent(
          new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
        )
    })
    return document.querySelector('[role="menu"]')?.textContent
  }
  expect(await menuOf('b')).not.toContain(keyLabel(PIN_KEY))
  await act(async () => {
    document.activeElement?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
    )
  })
  await act(async () => root.unmount())
  root = createRoot(host)
  await render([chat('a'), chat('b')], 'a')
  const text = await menuOf('a')
  expect(text).toContain(keyLabel(PIN_KEY))
  expect(text).toContain(keyLabel(ARCHIVE_KEY))
})
