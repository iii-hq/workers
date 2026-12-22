// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'
import { automaticRegistrySearch } from '@/lib/registry-search'
import { AddProviderPanel } from './AddProviderPanel'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const { fetchRegistry } = vi.hoisted(() => ({
  fetchRegistry: vi.fn<() => Promise<unknown>>(),
}))
vi.mock('@/lib/registry-search', () => ({
  automaticRegistrySearch: vi.fn(async () => true),
}))
vi.mock('@/lib/workers-registry', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/workers-registry')>()),
  fetchRegistryProviders: fetchRegistry,
}))

describe('AddProviderPanel search results', () => {
  it('does not send a search while typing with automatic search off', async () => {
    vi.mocked(automaticRegistrySearch).mockResolvedValueOnce(false)
    fetchRegistry.mockClear().mockResolvedValueOnce([])
    const container = document.body.appendChild(document.createElement('div'))
    const root = createRoot(container)
    try {
      for (const query of ['de', 'deep']) {
        await act(async () =>
          root.render(
            <AddProviderPanel
              installedWorkerNames={[]}
              providers={[]}
              query={query}
            />,
          ),
        )
      }
      expect(container.textContent).toContain('Registry search is off')
      expect(fetchRegistry).not.toHaveBeenCalled()
      await act(async () => container.querySelector('button')?.click())
      expect(fetchRegistry).toHaveBeenCalledTimes(1)
    } finally {
      act(() => root.unmount())
      container.remove()
    }
  })
  it('says the registry is unreachable, never that nothing matches', async () => {
    fetchRegistry.mockRejectedValueOnce(new Error('offline'))
    fetchRegistry.mockRejectedValueOnce(new Error('still offline'))
    fetchRegistry.mockResolvedValueOnce([
      {
        name: 'provider-deepseek',
        description: 'DeepSeek provider worker',
        version: '0.2.1',
        tags: ['provider'],
      },
    ])
    const counts: Array<number | null> = []
    const container = document.body.appendChild(document.createElement('div'))
    const root = createRoot(container)
    try {
      await act(async () =>
        root.render(
          <AddProviderPanel
            installedWorkerNames={[]}
            providers={[]}
            query="deep"
            onMatchCount={(count) => counts.push(count)}
          />,
        ),
      )
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(
        'registry is unreachable',
      )
      // Unknown, not zero: the dialog keeps its "No match" note back.
      expect(counts).not.toContain(0)
      const retry = [...container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Retry',
      )
      retry?.focus()
      await act(async () => retry?.click())
      expect(document.activeElement).toBe(retry)
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(
        'registry is unreachable',
      )
      const again = [...container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Retry',
      )
      await act(async () => again?.click())
      expect(document.activeElement?.textContent).toBe('Provider list loaded.')
      expect(
        container.querySelector('[data-registry-provider="provider-deepseek"]'),
      ).not.toBeNull()
      expect(counts.at(-1)).toBe(1)
    } finally {
      act(() => root.unmount())
      container.remove()
    }
  })
})
