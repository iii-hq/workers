// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { type PaneActions, PaneActionsProvider } from '@/lib/pane-actions'
import { subscribePanelOpen } from '@/lib/panel-context'
import { registerExtPage } from '@/lib/ui-slots'
import type { PageCommand } from '@/types/injectable-ui'
import { ChatPageButtons } from './ChatPageButtons'

;(
  globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let container: HTMLDivElement
let root: Root
const cleanups: Array<() => void> = []

function registerPage(id: string, title: string, withButton: boolean) {
  cleanups.push(
    registerExtPage({
      id,
      title,
      belongsTo: 'chat',
      scope: 'ide',
      path: 'ide/page.js',
      render: () => null,
      ...(withButton
        ? { chatButton: { icon: <svg />, shortcut: 'Mod+J' } }
        : {}),
    }),
  )
}

beforeEach(() => {
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  for (const cleanup of cleanups.splice(0)) cleanup()
})

const commands = () => {
  const registered: PageCommand[] = []
  return {
    registered,
    api: {
      register: vi.fn((rows: readonly PageCommand[]) => {
        registered.push(...rows)
        return () => {}
      }),
    },
  }
}

function render(
  actions: PaneActions | undefined,
  api?: ReturnType<typeof commands>['api'],
) {
  act(() =>
    root.render(
      <TooltipProvider>
        <PaneActionsProvider actions={actions}>
          <ChatPageButtons conversationId="chat-a" commands={api} />
        </PaneActionsProvider>
      </TooltipProvider>,
    ),
  )
}

const pane = (openScreens: PaneActions['openScreens']) => ({
  split: vi.fn(),
  togglePage: vi.fn(),
  openScreens,
  busy: false,
})
const button = () =>
  container.querySelector<HTMLButtonElement>(
    '[data-chat-page-button="ide-terminal"]',
  )

describe('ChatPageButtons', () => {
  it('has a button for the pages that ask for one, and no other', () => {
    registerPage('ide', 'IDE', false)
    registerPage('ide-terminal', 'Terminal', true)
    render(pane([]))
    expect(container.querySelectorAll('button')).toHaveLength(1)
    expect(button()?.getAttribute('aria-label')).toBe('Terminal')
  })

  it('says whether the page is there, and toggles it', () => {
    registerPage('ide-terminal', 'Terminal', true)
    const closed = pane([])
    render(closed)
    expect(button()?.getAttribute('aria-pressed')).toBe('false')
    act(() => button()?.click())
    expect(closed.togglePage).toHaveBeenCalledExactlyOnceWith(
      'ext:ide-terminal',
    )
    render(pane(['ext:ide-terminal']))
    expect(button()?.getAttribute('aria-pressed')).toBe('true')
  })

  it('opens the page for this chat on a phone, which has no panes', () => {
    registerPage('ide-terminal', 'Terminal', true)
    const opened = vi.fn()
    cleanups.push(subscribePanelOpen(opened))
    render(undefined)
    act(() => button()?.click())
    expect(opened).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({
        pageId: 'ide-terminal',
        conversationId: 'chat-a',
      }),
    )
  })

  it('gives the chat the shortcut once, and it does what the button does now', () => {
    registerPage('ide-terminal', 'Terminal', true)
    const { api, registered } = commands()
    render(pane([]), api)
    const later = pane(['ext:ide-terminal'])
    render(later, api)
    expect(registered).toHaveLength(1)
    expect(registered[0]).toMatchObject({
      shortcut: 'Mod+J',
      firesWhileTyping: true,
    })
    act(() => registered[0]?.run())
    expect(later.togglePage).toHaveBeenCalledOnce()
  })
})
