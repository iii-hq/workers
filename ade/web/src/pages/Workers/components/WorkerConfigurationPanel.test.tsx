// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ConfigFormProps } from '@/types/injectable-ui'
import { WorkerConfigurationPanel } from './WorkerConfigurationPanel'

const harness = vi.hoisted(() => ({
  schema: {
    data: undefined as unknown,
    error: null as Error | null,
    refetch: vi.fn(),
  },
  value: { model: 'jev-latest' } as unknown,
  stored: { model: 'jev-latest' } as unknown,
  save: vi.fn(),
}))

vi.mock('@/pages/Configuration/tabs/WorkersTab/hooks', () => ({
  useConfigurationSchema: () => harness.schema,
  useConfigurationValue: () => ({
    data: harness.value,
    isLoading: false,
    isError: false,
  }),
  useSetConfiguration: () => ({ mutateAsync: harness.save }),
}))
// What the engine holds when Save reads the entry again.
vi.mock('@/pages/Configuration/tabs/WorkersTab/api', async (original) => ({
  ...(await original<object>()),
  getConfiguration: async () => harness.stored,
}))

/** The worker's own form, as its UI script registers it. */
function ModelForm({ value, onChange, requestCloseSettings }: ConfigFormProps) {
  const model = (value as { model?: string } | null)?.model ?? ''
  return (
    <input
      aria-label="model"
      data-can-close-settings={!!requestCloseSettings}
      value={model}
      onChange={(event) =>
        onChange({ ...(value as object), model: event.target.value })
      }
    />
  )
}

vi.mock('@/lib/ui-slots', () => ({
  useExtConfigForm: (id: string) =>
    id === 'judge-typesafe'
      ? { configurationId: id, component: ModelForm, layout: 'contained' }
      : undefined,
  useUiAssetsStatus: () => 'ready',
  isExtConfigFormPending: () => false,
}))

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  harness.schema = { data: undefined, error: null, refetch: vi.fn() }
  harness.value = { model: 'jev-latest' }
  harness.stored = harness.value
  harness.save.mockReset()
  harness.save.mockImplementation(async ({ value }) => ({
    new_value: value,
    old_value: null,
  }))
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

const ENTRY = {
  id: 'judge-typesafe',
  name: 'judge-typesafe',
  description: 'TypeSafe judge',
  schema: { type: 'object' },
}

async function render(
  props: Partial<Parameters<typeof WorkerConfigurationPanel>[0]> = {},
) {
  await act(async () => {
    root.render(
      <WorkerConfigurationPanel configurationId="judge-typesafe" {...props} />,
    )
  })
}

function setInput(input: HTMLInputElement, text: string) {
  const setValue = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  setValue?.call(input, text)
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

describe('WorkerConfigurationPanel', () => {
  it("renders the worker's form without the Settings header and saves through the host", async () => {
    harness.schema.data = ENTRY
    const onDirtyChange = vi.fn()
    const onSaved = vi.fn()
    await render({ onDirtyChange, onSaved })
    // The surface around it titles the page: no Settings header here.
    expect(container.querySelector('header')).toBeNull()
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="model"]',
    )
    expect(input?.value).toBe('jev-latest')
    expect(input?.dataset.canCloseSettings).toBe('false')
    await act(async () => setInput(input as HTMLInputElement, 'jev-2'))
    expect(onDirtyChange).toHaveBeenLastCalledWith(true)
    const save = [...container.querySelectorAll('button')].find(
      (button) => button.textContent === 'Save changes',
    )
    await act(async () => save?.click())
    expect(harness.save.mock.calls[0]?.[0]).toEqual({
      id: 'judge-typesafe',
      value: { model: 'jev-2' },
      // What Save read, so that the engine can tell whether it changed.
      expected: { model: 'jev-latest' },
    })
    expect(onSaved).toHaveBeenCalledWith({ model: 'jev-2' })
  })

  it('keeps a setting changed elsewhere while the panel was open', async () => {
    harness.schema.data = ENTRY
    await render()
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="model"]',
    )
    await act(async () => setInput(input as HTMLInputElement, 'jev-2'))
    harness.stored = { model: 'jev-latest', timeout: 9 }
    const save = [...container.querySelectorAll('button')].find(
      (button) => button.textContent === 'Save changes',
    )
    await act(async () => save?.click())
    expect(harness.save.mock.calls[0]?.[0].value).toEqual({
      model: 'jev-2',
      timeout: 9,
    })
  })

  it('shows a skeleton until the entry loads, and a retry when it cannot', async () => {
    await render()
    expect(
      container.querySelector('[aria-label="Loading settings"]'),
    ).not.toBeNull()
    harness.schema.error = new Error('configuration worker is down')
    await render()
    expect(container.textContent).toContain('configuration worker is down')
    const retry = [...container.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('Retry'),
    )
    await act(async () => retry?.click())
    expect(harness.schema.refetch).toHaveBeenCalled()
  })

  it('renders nothing without a configuration id', async () => {
    await render({ configurationId: null })
    expect(container.innerHTML).toBe('')
  })
})
