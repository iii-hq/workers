// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { readOwnKeys, setOwnKeys } from '@/lib/keybindings/own-keys'
import { bindingsFor, KEYBINDINGS } from '@/lib/keybindings/registry'
import { registerPageCommands, resetPageCommands } from '@/lib/page-commands'

const config = vi.hoisted(() => ({
  value: {} as Record<string, unknown> | null,
  written: vi.fn(),
}))
vi.mock('@/lib/console-config', () => ({
  fetchConsoleConfigValue: async () => config.value,
  setConsoleConfigValue: async (value: Record<string, unknown>) => {
    config.written(value)
    config.value = value
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    throw new Error('no engine')
  },
}))

import { ConsoleOwnKeys } from '@/hooks/use-own-keys'
import { orderedShortcutGroups, ShortcutsDialog } from './ShortcutsDialog'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

describe('orderedShortcutGroups', () => {
  it('lists every registry group once, from anywhere to inside the palette', () => {
    const groups = orderedShortcutGroups('mac')
    expect(groups.map((group) => group.group)).toEqual([
      'ADE',
      'Chat',
      'Go to',
      'Workspace',
      'Search',
    ])
    const listed = groups.flatMap((group) => group.entries.map((e) => e.id))
    expect(new Set(listed).size).toBe(listed.length)
    expect(listed.sort()).toEqual(KEYBINDINGS.map((d) => d.id).sort())
  })

  it('describes each group with where its keys work', () => {
    for (const group of orderedShortcutGroups('other')) {
      expect(group.detail.length).toBeGreaterThan(0)
      expect(group.entries.length).toBeGreaterThan(0)
    }
  })
})

describe('ShortcutsDialog', () => {
  let root: Root
  let host: HTMLDivElement

  beforeEach(() => {
    host = document.createElement('div')
    document.body.appendChild(host)
    root = createRoot(host)
  })

  afterEach(() => {
    act(() => root.unmount())
    host.remove()
    setOwnKeys({})
    resetPageCommands()
  })

  /** What was written is told to the page a moment later. */
  const settle = (ms = 20) =>
    act(() => new Promise<void>((resolve) => setTimeout(resolve, ms)))
  const render = async (onOpenChange = vi.fn()) => {
    await act(async () =>
      root.render(
        <QueryClientProvider client={new QueryClient()}>
          <TooltipProvider>
            <ConsoleOwnKeys />
            <ShortcutsDialog open onOpenChange={onOpenChange} />
          </TooltipProvider>
        </QueryClientProvider>,
      ),
    )
    // Drawn only now: the entry is read, and the dialog takes the focus, a
    // moment later.
    await settle(100)
  }
  const labelled = (label: string) =>
    document.querySelector<HTMLElement>(`[aria-label="${label}"]`)
  const press = async (el: Element | null, init: KeyboardEventInit) => {
    await act(async () => {
      el?.dispatchEvent(
        new KeyboardEvent('keydown', {
          bubbles: true,
          cancelable: true,
          ...init,
        }),
      )
    })
    await settle()
  }
  const record = async (title: string, init: KeyboardEventInit) => {
    const keys = labelled(`Change the keys: ${title}`)
    expect(keys, `the keys of ${title}`).not.toBeNull()
    await act(async () => keys?.click())
    expect(keys?.dataset.recording, 'it records').toBeDefined()
    await press(keys, init)
    return keys
  }

  it('renders every shortcut under its group with key caps', async () => {
    config.value = null
    await render()
    const dialog = document.body.querySelector('[role="dialog"]')
    expect(dialog).not.toBeNull()
    expect(dialog?.textContent).toContain('Keyboard shortcuts')
    for (const definition of KEYBINDINGS) {
      expect(dialog?.textContent).toContain(definition.title)
    }
    expect(dialog?.querySelectorAll('kbd').length).toBeGreaterThan(
      KEYBINDINGS.length,
    )
    for (const heading of ['ADE', 'Chat', 'Go to', 'Workspace', 'Search']) {
      expect(
        [...(dialog?.querySelectorAll('h3') ?? [])].some(
          (h) => h.textContent === heading,
        ),
      ).toBe(true)
    }
  })

  it('records other keys, keeps them, and puts the default back', async () => {
    config.value = { http_port: 3113 }
    await render()
    const heard = vi.fn()
    window.addEventListener('keydown', heard)
    const keys = await record('New workspace', {
      key: 'j',
      altKey: true,
      code: 'KeyJ',
    })
    window.removeEventListener('keydown', heard)
    // The ADE itself hears nothing of what is recorded.
    expect(heard).not.toHaveBeenCalled()
    expect(config.written).toHaveBeenLastCalledWith({
      http_port: 3113,
      keybindings: { 'workspace.create': { other: 'Alt+J' } },
    })
    expect(bindingsFor('workspace.create', 'other')).toEqual(['Alt+J'])
    expect(keys?.textContent).toContain('J')
    await act(async () =>
      labelled('Put the default keys back: New workspace')?.click(),
    )
    await settle()
    expect(config.written).toHaveBeenLastCalledWith({ http_port: 3113 })
    expect(bindingsFor('workspace.create', 'other')).toEqual(['Alt+T'])
  })

  it('says by what keys are taken, and leaves them with it', async () => {
    config.value = {}
    config.written.mockClear()
    const onOpenChange = vi.fn()
    await render(onOpenChange)
    const keys = await record('New workspace', {
      key: 'w',
      altKey: true,
      code: 'KeyW',
    })
    const said = () => document.querySelector('[role="status"]')?.textContent
    expect(said()).toBe('Not possible: the ADE uses it for "Close workspace".')
    await press(keys, { key: 'x' })
    expect(said()).toBe('Not possible: add Ctrl or Alt.')
    await press(keys, { key: 'Escape' })
    expect(said()).toBeUndefined()
    expect(onOpenChange).not.toHaveBeenCalled()
    expect(config.written).not.toHaveBeenCalled()
  })

  it('takes keys away, also from what an open page offers', async () => {
    config.value = {}
    registerPageCommands(
      {
        pageId: 'chat',
        pageTitle: 'Chat',
        source: 'page',
        paneId: 'pane',
        commands: [
          { id: 'latest', title: 'Scroll to end', shortcut: 'End', run() {} },
          { id: 'hide', title: 'Hide', shortcut: 'Alt+J', run() {} },
          { id: 'show', title: 'Show', shortcut: 'Alt+J', run() {} },
        ],
      },
      'other',
    )
    await render()
    expect(document.body.textContent).toContain('In Chat')
    const keys = await record('Scroll to end', { key: 'Backspace' })
    expect(config.written).toHaveBeenLastCalledWith({
      keybindings: { 'chat.latest': { other: [] } },
    })
    expect(keys?.textContent).toBe('None')
    // Two with one key are one row, and stay so.
    await record('Hide, Show', { key: 'k', altKey: true, code: 'KeyK' })
    expect(config.written).toHaveBeenLastCalledWith({
      keybindings: {
        'chat.latest': { other: [] },
        'chat.hide': { other: 'Alt+K' },
        'chat.show': { other: 'Alt+K' },
      },
    })
  })

  it('follows what was written elsewhere, by hand too', async () => {
    setOwnKeys(readOwnKeys({ 'workspace.create': 'Mod+J', 'app.settings': 7 }))
    expect(bindingsFor('workspace.create', 'mac')).toEqual(['Mod+J'])
    expect(bindingsFor('app.settings', 'mac')).toEqual(['Ctrl+,'])
  })

  it('says what it can’t read, on the row or above them all', async () => {
    config.value = {
      keybindings: {
        'workspace.create': ['Hyper+J', 'Alt+J'],
        'app.settings': 'Alt+',
        'palette.next': 'Alt+J',
        'chat.nobody': 7,
      },
    }
    await render()
    const row = (title: string) =>
      labelled(`Change the keys: ${title}`)?.closest('li')?.textContent
    expect(row('New workspace')).toContain('“Hyper+J”, which can’t be read')
    expect(row('Open settings')).toContain('“Alt+”, which can’t be read')
    expect(row('Close workspace')).not.toContain('can’t be read')
    expect(document.body.textContent).toContain(
      'chat.nobody: The settings have “7”',
    )
    expect(document.body.textContent).toContain('These keys are fixed.')
    // Put back, it is gone from the settings.
    await act(async () =>
      labelled('Put the default keys back: Open settings')?.click(),
    )
    await settle()
    expect(row('Open settings')).not.toContain('can’t be read')
  })
})
