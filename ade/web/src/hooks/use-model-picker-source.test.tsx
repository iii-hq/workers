// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { useModelPickerSource } from './use-model-picker-source'

const mocks = vi.hoisted(() => ({
  providers: vi.fn(),
  catalog: vi.fn(),
  harnessModels: vi.fn(),
  harnessChanges: vi.fn(),
  routerChanges: vi.fn(),
}))
vi.mock(
  '@/lib/models-catalog',
  async (original) =>
    ({
      ...(await original<typeof import('@/lib/models-catalog')>()),
      fetchProviderList: mocks.providers,
      fetchModelsCatalog: mocks.catalog,
      fetchHarnessModels: mocks.harnessModels,
      subscribeModelChanges: async () => {
        mocks.routerChanges()
        return () => {}
      },
      subscribeProviderChanges: async () => () => {},
      subscribeHarnessModelChanges: mocks.harnessChanges,
    }) satisfies typeof import('@/lib/models-catalog'),
)
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

it('an older provider/catalog snapshot cannot overwrite a newer retry result', async () => {
  let first!: (providers: ProviderListEntry[]) => void
  let second!: (providers: ProviderListEntry[]) => void
  mocks.providers
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          first = resolve
        }),
    )
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          second = resolve
        }),
    )
  mocks.catalog.mockResolvedValue([])
  let source!: ReturnType<typeof useModelPickerSource>
  function Probe() {
    source = useModelPickerSource('real', true)
    return <output>{source.presentProviders[0]?.discovery?.outcome}</output>
  }
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  const provider = (outcome: 'billing' | 'success'): ProviderListEntry => ({
    id: 'xai',
    display_name: 'xAI',
    supports_model_listing: true,
    available: true,
    discovery: { outcome, stale: false, checked_at_ms: 1 },
  })
  try {
    await act(async () => root.render(<Probe />))
    let refresh!: Promise<void>
    await act(async () => {
      refresh = source.refresh()
    })
    await act(async () => {
      second([provider('success')])
      await refresh
    })
    expect(container.textContent).toBe('success')
    await act(async () => first([provider('billing')]))
    expect(container.textContent).toBe('success')
  } finally {
    act(() => root.unmount())
    container.remove()
  }
})

it('reads the harness’s model list, not the router, once the engine has it (chat harnesses D15)', async () => {
  mocks.providers.mockReset()
  mocks.catalog.mockReset()
  mocks.routerChanges.mockReset()
  mocks.harnessModels.mockReset()
  mocks.harnessChanges.mockReset()
  let changed!: (provider: string | undefined) => void
  mocks.harnessChanges.mockImplementation(
    async (_harness: string, onChange: (provider?: string) => void) => {
      changed = onChange
      return () => {}
    },
  )
  mocks.harnessModels.mockResolvedValue({
    providers: [
      {
        id: 'anthropic',
        display_name: 'Anthropic',
        supports_model_listing: true,
        available: true,
      },
    ],
    rows: [
      {
        id: 'claude-opus-5-5',
        provider: 'anthropic',
        display_name: 'Claude Opus 5.5',
      },
    ],
  })
  let source!: ReturnType<typeof useModelPickerSource>
  function Probe() {
    source = useModelPickerSource('real', true, {
      harness: 'iii',
      viaHarness: true,
    })
    return <output>{source.modelOptions.map((o) => o.id).join(',')}</output>
  }
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  vi.useFakeTimers()
  try {
    await act(async () => root.render(<Probe />))
    expect(mocks.harnessModels).toHaveBeenCalledWith('iii')
    expect(mocks.providers).not.toHaveBeenCalled()
    expect(mocks.catalog).not.toHaveBeenCalled()
    expect(mocks.routerChanges).not.toHaveBeenCalled()
    expect(mocks.harnessChanges).toHaveBeenCalledWith(
      'iii',
      expect.any(Function),
    )
    expect(container.textContent).toBe('anthropic::claude-opus-5-5')
    expect(source.presentProviders.map((p) => p.id)).toEqual(['anthropic'])
    // The change event re-reads the list (after the short debounce).
    await act(async () => {
      changed('anthropic')
      await vi.advanceTimersByTimeAsync(200)
    })
    expect(mocks.harnessModels).toHaveBeenCalledTimes(2)
  } finally {
    vi.useRealTimers()
    act(() => root.unmount())
    container.remove()
  }
})
