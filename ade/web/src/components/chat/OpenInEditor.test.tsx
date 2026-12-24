// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from '@/components/ui/DropdownMenu'
import { createKeyDispatcher } from '@/hooks/use-keybindings'
import {
  bindingsFor,
  resolveBindings,
  shortcutClaimReason,
} from '@/lib/keybindings/registry'
import {
  getPageCommands,
  offeredPageCommands,
  paneCommands,
  registerPageCommands,
  resetPageCommands,
} from '@/lib/page-commands'
import { savePreferredEditor } from '@/lib/preferred-editor'
import type { PageCommandsApi } from '@/types/injectable-ui'

const follow = vi.hoisted(() => vi.fn())
vi.mock('@/lib/follow-link', () => ({ followLink: follow }))

import {
  EditorMenuItems,
  OPEN_IN_EDITOR_SHORTCUT,
  OpenInEditorControl,
  useOpenInEditorCommand,
} from './OpenInEditor'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(() => {
  localStorage.clear()
  resetPageCommands()
  follow.mockClear()
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const render = (node: ReactNode) =>
  act(async () => root.render(<TooltipProvider>{node}</TooltipProvider>))
const button = (label: string) =>
  document.querySelector<HTMLElement>(`button[aria-label="${label}"]`)
const press = (element: HTMLElement | null | undefined) =>
  act(async () => element?.click())
const items = () => [
  ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
]
const item = (text: string) =>
  items().find((row) => row.textContent?.includes(text))

describe('OpenInEditorControl', () => {
  it('opens the folder in the preferred editor with one click', async () => {
    await render(<OpenInEditorControl folder="/work/orchard" />)
    await press(button('Open in VS Code'))
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'vscode://file/work/orchard?windowId=_blank',
    )
  })

  it('follows a pick from its menu', async () => {
    await render(<OpenInEditorControl folder="/work/orchard" />)
    await press(button('Choose an editor'))
    await press(item('Open in Zed'))
    expect(follow).toHaveBeenCalledExactlyOnceWith('zed://file/work/orchard')
    expect(button('Open in Zed')).not.toBeNull()
  })

  it('follows a pick made in another tab, and storage cleared there', async () => {
    await render(<OpenInEditorControl folder="/work/orchard" />)
    // Another tab writes without this one's own event.
    const elsewhere = (key: string | null) =>
      act(async () =>
        window.dispatchEvent(new StorageEvent('storage', { key })),
      )
    localStorage.setItem('iii-preferred-editor', 'zed')
    await elsewhere('iii-preferred-editor')
    expect(button('Open in Zed')).not.toBeNull()
    localStorage.clear()
    await elsewhere(null)
    expect(button('Open in VS Code')).not.toBeNull()
  })

  it('shows nothing on a phone or a tablet', async () => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query.includes('pointer: coarse'),
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    await render(<OpenInEditorControl folder="/work/orchard" />)
    expect(host.querySelector('button')).toBeNull()
    vi.unstubAllGlobals()
  })

  it('shows nothing without a folder, or for one no link may name', async () => {
    for (const folder of [null, '/../evil/w']) {
      await render(<OpenInEditorControl folder={folder} />)
      expect(host.querySelector('button')).toBeNull()
    }
  })
})

describe('EditorMenuItems', () => {
  it('lists every editor and puts the key on the preferred one', async () => {
    savePreferredEditor('cursor')
    await render(
      <DropdownMenu defaultOpen>
        <DropdownMenuTrigger>menu</DropdownMenuTrigger>
        <DropdownMenuContent>
          <EditorMenuItems
            target={{ path: '/work/orchard', kind: 'folder' }}
            shortcut
          />
        </DropdownMenuContent>
      </DropdownMenu>,
    )
    const withKey = items().filter((row) =>
      row.querySelector('[data-slot="dropdown-menu-shortcut"]'),
    )
    expect(items()).toHaveLength(4)
    expect(items()[3].textContent).toBe('Editor settings…')
    expect(withKey).toHaveLength(1)
    expect(withKey[0].textContent).toContain('Open in Cursor')
  })
})

describe('the shortcut', () => {
  const api = (paneId: string): PageCommandsApi => ({
    register: (commands) =>
      registerPageCommands(
        { pageId: 'chat', source: 'page', paneId, commands },
        'mac',
      ),
  })
  function Pane({
    api,
    folder,
  }: {
    api: PageCommandsApi
    folder: string | null
  }) {
    useOpenInEditorCommand(api, folder)
    return <textarea />
  }

  it('is free on both platforms: not the ADE\u2019s, not the browser\u2019s', () => {
    for (const platform of ['mac', 'other'] as const) {
      for (const key of resolveBindings(OPEN_IN_EDITOR_SHORTCUT, platform)) {
        expect(shortcutClaimReason(key, platform)).toBeNull()
        expect(bindingsFor('project.add', platform)).not.toContain(key)
      }
    }
  })

  it('opens the folder of the chat that has the focus, also while typing', async () => {
    const [left, right] = [api('left'), api('right')]
    await render(
      <>
        <div data-workspace-pane-id="left">
          <Pane api={left} folder="/work/pears" />
        </div>
        <div data-workspace-pane-id="right">
          <Pane api={right} folder="/work/plums" />
        </div>
      </>,
    )
    const { onKeyDown } = createKeyDispatcher(() => ({}), 'mac', paneCommands)
    const preventDefault = vi.fn()
    onKeyDown({
      key: 'o',
      code: 'KeyO',
      metaKey: true,
      ctrlKey: true,
      altKey: false,
      shiftKey: false,
      isComposing: false,
      repeat: false,
      target: host.querySelectorAll('textarea')[1],
      preventDefault,
    })
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'vscode://file/work/plums?windowId=_blank',
    )
    expect(preventDefault).toHaveBeenCalled()
  })

  it('has a palette row per folder: two chats offer both, not only the first', async () => {
    const offered = () =>
      offeredPageCommands(getPageCommands()).map((row) => row.command)
    await render(
      <>
        <Pane api={api('left')} folder="/work/one/orchard" />
        <Pane api={api('right')} folder="/work/two/orchard" />
      </>,
    )
    expect(offered().map((command) => command.detail)).toEqual([
      'Open orchard (/work/one/orchard)',
      'Open orchard (/work/two/orchard)',
    ])
    offered()[1].run()
    expect(follow).toHaveBeenCalledExactlyOnceWith(
      'vscode://file/work/two/orchard?windowId=_blank',
    )
    await render(
      <>
        <Pane api={api('left')} folder="/work/one/orchard" />
        <Pane api={api('right')} folder="/work/one/orchard" />
      </>,
    )
    expect(offered()).toHaveLength(1)
  })

  it('names the preferred editor in the palette, and leaves without a folder', async () => {
    const pane = api('left')
    await render(<Pane api={pane} folder="/work/pears" />)
    expect(getPageCommands().map((row) => row.command.title)).toEqual([
      'Open in VS Code',
    ])
    await act(async () => savePreferredEditor('zed'))
    expect(getPageCommands().map((row) => row.command.title)).toEqual([
      'Open in Zed',
    ])
    await render(<Pane api={pane} folder={null} />)
    expect(getPageCommands()).toEqual([])
  })
})
