// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { onPaletteOpenRequest } from '@/lib/palette/open-request'
import { ConversationSidebar } from './ConversationSidebar'

let root: Root
let host: HTMLElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  window.localStorage.clear()
  vi.unstubAllGlobals()
})

const draw = (props: Partial<Parameters<typeof ConversationSidebar>[0]> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[]}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          onCreate={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const row = () => host.querySelector('nav[aria-label="Chat actions"]')
const names = () =>
  [...(row()?.querySelectorAll('button') ?? [])].map((button) =>
    button.getAttribute('aria-label'),
  )
const click = (name: string) =>
  act(async () =>
    host.querySelector<HTMLElement>(`[aria-label="${name}"]`)?.click(),
  )
const menuRow = async (name: string) => {
  await click('Chat view options')
  return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
    (item) => item.textContent?.startsWith(name),
  )
}
const choose = async (name: string) => {
  const item = await menuRow(name)
  await act(async () => item?.click())
}

describe('the top of the chat list', () => {
  it('is one row: Search, the view options, New chat', async () => {
    const onCreate = vi.fn()
    const opened = vi.fn()
    const off = onPaletteOpenRequest(opened)
    await draw({ onCreate, onImport: vi.fn() })
    expect(names()).toEqual([
      'Search and commands',
      'Chat view options',
      'New chat',
    ])
    await click('New chat')
    expect(onCreate).toHaveBeenCalledOnce()
    await click('Search and commands')
    expect(opened).toHaveBeenCalledOnce()
    off()
  })

  it.each([
    ['left', 'pl-10', 'pr-10'],
    ['right', 'pr-10', 'pl-10'],
  ] as const)(
    "stops short of the sidebar's own button on the %s",
    async (side, kept, free) => {
      await draw({ toggleGutter: side })
      expect(row()?.classList.contains(kept)).toBe(true)
      expect(row()?.classList.contains(free)).toBe(false)
    },
  )

  it('starts one in this project with Shift, where there is one', async () => {
    const onCreate = vi.fn()
    const onCreateBeside = vi.fn()
    const shiftClick = () =>
      act(async () => {
        host
          .querySelector('[aria-label="New chat"]')
          ?.dispatchEvent(
            new MouseEvent('click', { bubbles: true, shiftKey: true }),
          )
      })
    await draw({ onCreate, onCreateBeside })
    await shiftClick()
    expect(onCreateBeside).toHaveBeenCalledOnce()
    expect(onCreate).not.toHaveBeenCalled()
    await click('New chat')
    expect(onCreate).toHaveBeenCalledOnce()
    await draw({ onCreate })
    await shiftClick()
    expect(onCreate).toHaveBeenCalledTimes(2)
  })

  it('has a button in the empty list too', async () => {
    const onCreate = vi.fn()
    await draw({ onCreate })
    const start = [...host.querySelectorAll('button')].find(
      (button) => button.textContent === 'Start a chat',
    )
    await act(async () => start?.click())
    expect(onCreate).toHaveBeenCalledOnce()
  })

  it('has a way back to the chat when the list is the whole page', async () => {
    const onClose = vi.fn()
    await draw({ narrow: true, onClose })
    expect(names().at(-1)).toBe('Hide chats')
    await click('Hide chats')
    expect(onClose).toHaveBeenCalledOnce()
  })

  it('has Add project and Import chats at the end of the view options', async () => {
    const onAddProject = vi.fn()
    const onImport = vi.fn()
    await draw({ onAddProject, onImport })
    await choose('Add project')
    expect(onAddProject).toHaveBeenCalledOnce()
    await choose('Import chats')
    expect(onImport).toHaveBeenCalledOnce()
  })
})
