// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import { ComposerEffortColumn } from './ComposerEffortColumn'
import { providerInstanceEntry } from './lib/instances'
import type { ProviderOptionDescriptor } from './lib/types'
import { loadOpenedParts } from './opened-parts'
import {
  ProviderModelPicker,
  type ProviderModelPickerProps,
} from './ProviderModelPicker'
import type { ModelEsque } from './providerIconUtils'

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

const optionDescriptors: ProviderOptionDescriptor[] = [
  {
    id: 'effort',
    label: 'Reasoning',
    type: 'select',
    options: [
      { id: 'low', label: 'Low' },
      { id: 'high', label: 'High', isDefault: true },
    ],
  },
]
const models: ModelEsque[] = [
  { slug: 'a::luna', name: 'Luna', capabilities: { optionDescriptors } },
  { slug: 'a::sol', name: 'Sol', capabilities: { optionDescriptors } },
]
const entry = providerInstanceEntry(
  BUILT_IN_HARNESS,
  { models, state: 'ready' },
  'iii',
)
const onPick = vi.fn()
let root: Root
let host: HTMLDivElement
const render = (
  model = 'a::luna',
  over: Partial<ProviderModelPickerProps> = {},
) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ProviderModelPicker
          activeInstanceId="iii"
          model={model}
          instanceEntries={[entry]}
          modelOptionsByInstance={new Map([['iii', models]])}
          favorites={[]}
          onToggleFavorite={() => {}}
          onInstanceModelChange={onPick}
          effortColumn={
            <ComposerEffortColumn
              traits={{
                instanceId: 'iii',
                model,
                models,
                onModelOptionsChange: () => {},
              }}
            />
          }
          {...over}
        />
      </TooltipProvider>,
    ),
  )
const find = (selector: string) => document.querySelector<HTMLElement>(selector)
const get = (selector: string) => {
  const found = find(selector)
  if (!found) throw new Error(`${selector} is missing`)
  return found
}
const click = (selector: string) => act(async () => get(selector).click())
const onLevels = () =>
  document.activeElement?.closest('[data-effort-levels]') != null
const TRIGGER = '[data-model-picker-trigger]'

// Its own test is `opened-parts.test.tsx`.
beforeAll(loadOpenedParts)
beforeEach(() => {
  vi.clearAllMocks()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
})

it('stays open after a pick, and goes on to the levels once the chat has the model', async () => {
  await render()
  await click(TRIGGER)
  await click('[data-model-option="a::sol"]')
  expect(onPick).toHaveBeenCalledWith('iii', 'a::sol')
  // The chat may check the model first.
  expect(onLevels()).toBe(false)
  await render('a::sol')
  expect(onLevels()).toBe(true)
})

it('leaves the focus with somebody who went on typing meanwhile', async () => {
  await render()
  await click(TRIGGER)
  await click('[data-model-option="a::sol"]')
  const search = get('[data-slot="combobox-input"]')
  await act(async () => {
    search.focus()
    search.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'l', bubbles: true }),
    )
  })
  await render('a::sol')
  expect(document.activeElement).toBe(search)
})

it('closes with a pick where there is no effort to choose', async () => {
  await render('a::luna', { effortColumn: undefined })
  await click(TRIGGER)
  await click('[data-model-option="a::sol"]')
  await vi.waitFor(() => expect(find('[data-model-picker-content]')).toBeNull())
})

it('names a model that is away and why the model is set', async () => {
  const gone = [{ slug: 'a::gone', name: 'Gone', isUnavailable: true }]
  await render('a::gone', {
    modelOptionsByInstance: new Map([['iii', gone]]),
    lockedReason: 'A profile sets the model.',
  })
  expect(get(TRIGGER).textContent).toContain('Unavailable')
  expect(get(TRIGGER).ariaLabel).toBe(
    'model: Gone (Unavailable), iii, A profile sets the model.',
  )
})

it('never shows another model than the chat’s when that is not listed yet', async () => {
  await render('a::later', { modelOptionsByInstance: new Map() })
  expect(get('[data-model-picker-name]').textContent).toBe('a::later')
})
