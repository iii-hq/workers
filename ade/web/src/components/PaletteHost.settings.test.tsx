// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const world = vi.hoisted(() => ({ approvalGateAvailable: true }))
vi.mock('@/components/RegistrySearch', () => ({
  RegistrySearch: () => null,
  useRegistryProviders: () => ({ workers: null }),
}))
vi.mock('@/components/chat/ModelLibraryHost', () => ({
  ModelLibraryHost: () => null,
}))
vi.mock('@/components/workspace/use-screen-options', () => ({
  useScreenOptions: () => ({ screenOptions: [], extPageTitles: {} }),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({
    conversations: [],
    select: vi.fn(),
    createNew: vi.fn(),
    active: null,
    backend: { id: 'mock' },
    presentProviders: [],
    approvalGateAvailable: world.approvalGateAvailable,
  }),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => new Promise(() => {}),
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { PaletteHost } from './PaletteHost'

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  world.approvalGateAvailable = true
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

const open = () => {
  const tab = { id: 'tab', columns: [], panes: [], screens: [] }
  return act(async () =>
    root.render(
      <TooltipProvider>
        <PaletteHost
          open
          onOpenChange={vi.fn()}
          openScreen={vi.fn()}
          workspace={
            { tabs: [tab], activeTabId: 'tab', activeTab: tab } as never
          }
          onOpenSettings={vi.fn()}
          onOpenShortcuts={vi.fn()}
          theme="dark"
          onThemeChange={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
}
const type = (text: string) =>
  act(async () => {
    const field = document.querySelector<HTMLInputElement>(
      'input[aria-label="Search the ADE"]',
    )
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(field, text)
    field?.dispatchEvent(new Event('input', { bubbles: true }))
  })
const rows = () =>
  [...document.querySelectorAll('[data-palette-index]')].map(
    (row) => row.textContent ?? '',
  )

it('lists the settings that match', async () => {
  await open()
  await type('interface theme')
  expect(rows()[0]).toContain('Interface theme')
  await type('permission mode')
  expect(rows().join()).toContain('Default permission mode')
})

it('lists a setting only once when an action has its name', async () => {
  await open()
  await type('model providers')
  expect(
    rows().filter((row) => row.startsWith('Model providers')),
  ).toHaveLength(1)
})

it('lists none this engine does not show', async () => {
  world.approvalGateAvailable = false
  await open()
  await type('permission mode')
  expect(rows().join()).not.toContain('Default permission mode')
})

it.each([
  ['settings', 'Open settings'],
  ['setup', 'Set up models and keys'],
  ['keyboard', 'Show keyboard shortcuts'],
])('still leads with the action for "%s"', async (text, title) => {
  await open()
  await type(text)
  expect(rows()[0]).toContain(title)
})
