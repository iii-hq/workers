// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  DropdownMenu,
  DropdownMenuContent,
} from '@/components/shadcn/dropdown-menu'
import { setUiAssetsStatus } from '@/lib/ui-slots'
import type { Conversation } from '@/types/chat'
import { ExportMenu, ExportToast } from './ExportMenu'

const read = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (id: string) =>
      id === 'session::messages' ? read() : { workers: [] },
  }),
}))

const chat: Conversation = {
  id: 'c1',
  title: 'Chat',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}
let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setUiAssetsStatus('ready')
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  setUiAssetsStatus('unavailable')
  read.mockReset()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const items = () =>
  Array.from(
    document.querySelectorAll<HTMLElement>('[data-row-menu] [role="menuitem"]'),
    (item) => item.textContent,
  )
const press = (label: string) =>
  act(async () =>
    Array.from(
      document.querySelectorAll<HTMLElement>(
        '[data-row-menu] [role="menuitem"]',
      ),
    )
      .find((item) => item.textContent === label)
      ?.click(),
  )
const toast = () =>
  document.querySelector('[data-side-chat-toast]')?.textContent
const show = (menu: boolean, hasSubagents = false) =>
  act(async () =>
    root.render(
      <>
        <ExportToast />
        {menu ? (
          <DropdownMenu open>
            <DropdownMenuContent>
              <ExportMenu conversation={chat} hasSubagents={hasSubagents} />
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
      </>,
    ),
  )
const open = async (hasSubagents = false) => {
  await show(true, hasSubagents)
  await act(async () =>
    document.querySelector<HTMLElement>('[aria-haspopup="menu"]')?.click(),
  )
}

it('offers the sub-agents only where there are some', async () => {
  await open()
  expect(items()).toEqual(['Copy as Markdown', 'Download as Markdown'])
  // A second click on Export would close it.
  await show(false)
  await open(true)
  expect(items()).toHaveLength(3)
})

it('goes on when the menu closes, runs once, and says how it ended', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {})
  let fail = () => {}
  read.mockImplementation(
    () =>
      new Promise((_, reject) => {
        fail = () => reject(new Error('offline'))
      }),
  )
  await open()
  await press('Copy as Markdown')
  await show(false)
  await open()
  expect(items()).toContain('Reading the chat…')
  await press('Reading the chat…')
  expect(read).toHaveBeenCalledTimes(1)
  await show(false)
  expect(toast()).toBeUndefined()
  await act(async () => {
    fail()
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
  expect(toast()).toContain('could not be copied')
  await open()
  expect(items()).toContain('Copy as Markdown')
})
