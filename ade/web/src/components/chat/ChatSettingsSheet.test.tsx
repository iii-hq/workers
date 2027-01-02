// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { ChatSettingsSheet } from './ChatSettingsSheet'
import { loadOpenedParts } from './model-picker/opened-parts'

const provider = (id: string, display_name: string) => ({
  id,
  display_name,
  supports_model_listing: true,
  configured: true,
  available: true,
})
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    presentProviders: [provider('anthropic', 'Anthropic')],
    modelOptions: [],
    refreshModels: async () => {},
  }),
}))
vi.mock('./AddProviderPanel', () => ({ AddProviderPanel: () => null }))
vi.mock('./ProviderConfigurationPanel', () => ({
  ProviderConfigurationPanel: (props: { className?: string }) => (
    <div data-provider-page className={props.className} />
  ),
}))

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
Element.prototype.scrollIntoView = () => {}
Element.prototype.scrollTo = () => {}
vi.stubGlobal(
  'ResizeObserver',
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
)

const agent = { ...BUILT_IN_HARNESS, id: 'acp-one', name: 'One' }
const onPick = vi.fn(() => ({ asks: true }))
let root: Root
let host: HTMLDivElement

function Sheet() {
  const [open, setOpen] = useState(true)
  return (
    <TooltipProvider>
      <button type="button" data-open onClick={() => setOpen(true)} />
      <ChatSettingsSheet
        open={open}
        onOpenChange={setOpen}
        model="one::luna"
        modelOptions={[{ id: 'one::luna', label: 'Luna' }]}
        modelProviders={[provider('one', 'One Cloud')]}
        harness="acp-one"
        harnessChoice={{
          entries: [
            {
              ...BUILT_IN_HARNESS,
              capabilities: { ...BUILT_IN_HARNESS.capabilities, model: false },
            },
            agent,
          ],
          reasonFor: () => null,
          note: null,
          onPick,
          onOpen: () => {},
        }}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={() => {}}
        onThinkingLevelChange={() => {}}
        onPermissionModeChange={() => {}}
      />
    </TooltipProvider>
  )
}
const click = async (selector: string) => {
  const found = document.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`${selector} is missing`)
  await act(async () => found.click())
}
const MODEL = '[aria-labelledby="chat-settings-model"] button'

// Its own test is `opened-parts.test.tsx`.
beforeAll(loadOpenedParts)
beforeEach(async () => {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(async () => root.render(<Sheet />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

it('lists iii’s own providers, also in an agent’s chat', async () => {
  await click(MODEL)
  await click('[aria-label="Add provider"], [aria-label="Add a provider"]')
  expect(document.body.textContent).toContain('Anthropic')
  expect(document.body.textContent).not.toContain('One Cloud')
})

it('keeps a provider’s page as wide as the sheet, whatever it says', async () => {
  await click(MODEL)
  await click('[aria-label="Add provider"], [aria-label="Add a provider"]')
  const row = [...document.querySelectorAll('button')].find((one) =>
    one.textContent?.includes('Anthropic'),
  )
  await act(async () => row?.click())
  // A save error is one line: a flex item that may not get narrower than it
  // pushes Reset and Save changes out of the sheet.
  expect(
    document
      .querySelector('[data-provider-page]')
      ?.classList.contains('min-w-0'),
  ).toBe(true)
})

it('opens on its first page again after a pick that asked', async () => {
  await click(MODEL)
  await click('[data-model-picker-sidebar] button[aria-label^="iii"]')
  await click('[data-model-option=":own"]')
  expect(onPick).toHaveBeenCalled()
  await click('[data-open]')
  expect(document.querySelector(MODEL)).not.toBeNull()
})
