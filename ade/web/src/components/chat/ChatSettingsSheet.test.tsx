// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { onModelLibraryRequest } from '@/lib/model-library/open'
import { ChatSettingsSheet } from './ChatSettingsSheet'

const provider = (id: string, display_name: string) => ({
  id,
  display_name,
  supports_model_listing: true,
  configured: true,
  available: true,
})
const models = vi.hoisted(() => ({ iii: [{ id: 'own' }] as object[] }))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => ({
    presentProviders: [provider('anthropic', 'Anthropic')],
    modelOptions: models.iii,
    refreshModels: async () => {},
  }),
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

beforeEach(async () => {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(async () => root.render(<Sheet />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

it('closes for the one dialog that adds agents and providers', async () => {
  const asked = vi.fn()
  const off = onModelLibraryRequest(asked)
  await click(MODEL)
  await click('[aria-label="Add provider"], [aria-label="Add a provider"]')
  off()
  expect(asked).toHaveBeenCalledWith({ view: 'add-provider' })
  expect(document.querySelector('[data-model-picker-sidebar]')).toBeNull()
})

it('leads to the providers one has while iii has no model yet', async () => {
  models.iii = []
  await act(async () => root.render(<Sheet />))
  const asked = vi.fn()
  const off = onModelLibraryRequest(asked)
  await click(MODEL)
  await click('[aria-label="Add provider"], [aria-label="Add a provider"]')
  off()
  models.iii = [{ id: 'own' }]
  expect(asked).toHaveBeenCalledWith({ view: 'library' })
})

it('opens on its first page again after a pick that asked', async () => {
  await click(MODEL)
  await click('[data-model-picker-sidebar] button[aria-label^="iii"]')
  await click('[data-model-option=":own"]')
  expect(onPick).toHaveBeenCalled()
  await click('[data-open]')
  expect(document.querySelector(MODEL)).not.toBeNull()
})
