// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS, type HarnessEntry } from '@/lib/harnesses'
import { providerInstanceEntry } from './lib/instances'
import { FAVORITES_TAB, type PickerTab } from './lib/picker-rows'
import { ModelPickerSidebar } from './ModelPickerSidebar'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const entry = (id: string, name: string, over: Partial<HarnessEntry> = {}) =>
  providerInstanceEntry(
    { ...BUILT_IN_HARNESS, id, name, ...over },
    { models: [], state: 'ready' },
    'iii',
  )
const entries = [
  entry('iii', 'iii'),
  entry('acp-codex', 'Codex'),
  entry('acp-grok', 'Grok', { state: 'sign_in', detail: 'Sign in first' }),
]
const onSelect = vi.fn()
const onFocusSearch = vi.fn()
let root: Root
let host: HTMLDivElement
const render = (
  setup = new Set<string>(),
  selected: PickerTab = 'iii',
  instanceEntries = entries,
) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ModelPickerSidebar
          selectedInstanceId={selected}
          chosenInstanceId="iii"
          onSelectInstance={onSelect}
          onFocusSearch={onFocusSearch}
          instanceEntries={instanceEntries}
          selectableUnavailableInstanceIds={setup}
        />
      </TooltipProvider>,
    ),
  )
const button = (label: string) => {
  const found = [...host.querySelectorAll('button')].find((el) =>
    el.getAttribute('aria-label')?.startsWith(label),
  )
  if (!found) throw new Error(`${label} is missing`)
  return found
}

beforeEach(() => {
  vi.clearAllMocks()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

it('shows the favorites, then every harness, and which one is open', async () => {
  await render()
  expect(
    [...host.querySelectorAll('button')].map((el) =>
      el.getAttribute('aria-label'),
    ),
  ).toEqual(['Starred', 'iii', 'Codex', 'Grok: Unavailable. Sign in first'])
  expect(button('iii').getAttribute('aria-pressed')).toBe('true')
  await act(async () => button('Codex').click())
  expect(onSelect).toHaveBeenCalledWith('acp-codex')
})

it('opens a harness that is not ready only where it can be set up', async () => {
  await render()
  await act(async () => button('Grok').click())
  expect(onSelect).not.toHaveBeenCalled()
  await render(new Set(['acp-grok']))
  await act(async () => button('Grok').click())
  expect(onSelect).toHaveBeenCalledWith('acp-grok')
})

it('goes right to the search', async () => {
  await render()
  await act(async () => {
    button('iii').dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
    )
  })
  expect(onFocusSearch).toHaveBeenCalled()
})

it('marks what is open, also beside a harness that is called favorites', async () => {
  const open = () =>
    [...host.querySelectorAll('button[aria-pressed="true"]')].map(
      (el) => el.textContent,
    )
  const named = [...entries, entry('favorites', 'Another')]
  await render(undefined, FAVORITES_TAB, named)
  expect(open()).toEqual(['Starred'])
  await render(undefined, 'favorites', named)
  expect(open()).toEqual(['Another'])
})

it('tells the line which harness is the chat’s, whatever is open', async () => {
  await render(undefined, 'acp-codex')
  expect(
    host
      .querySelector('[data-line-harness="set"]')
      ?.getAttribute('data-model-picker-provider'),
  ).toBe('iii')
})
