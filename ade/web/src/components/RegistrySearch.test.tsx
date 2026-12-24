// @vitest-environment jsdom
import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { RegistrySearch, useRegistryProviders } from './RegistrySearch'

const { read, fetchProviders } = vi.hoisted(() => ({
  read: vi.fn(),
  fetchProviders: vi.fn(),
}))
vi.mock('@/lib/registry-search', () => ({ readRegistrySearch: read }))
vi.mock('@/lib/workers-registry', () => ({
  fetchRegistryProviders: fetchProviders,
}))
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

function View({ open }: { open: boolean }) {
  const registry = useRegistryProviders({ active: open, cache: true })
  if (!open) return null
  if (registry.manualReason || registry.error)
    return (
      <RegistrySearch
        reason={registry.manualReason}
        failed={registry.error}
        searching={registry.searching}
        searchOnce={registry.searchOnce}
      />
    )
  return <span>{registry.workers?.[0]?.name}</span>
}
describe('provider registry searches', () => {
  let host: HTMLDivElement
  let root: Root
  beforeEach(() => {
    host = document.body.appendChild(document.createElement('div'))
    root = createRoot(host)
    read.mockReset().mockResolvedValue('disabled')
    fetchProviders.mockReset().mockResolvedValue([{ name: 'provider-local' }])
  })
  afterEach(() => {
    act(() => root.unmount())
    host.remove()
  })
  const show = async (open: boolean) =>
    act(async () =>
      root.render(
        <StrictMode>
          <View open={open} />
        </StrictMode>,
      ),
    )
  it('only contacts the registry on a deliberate search and forgets it on close', async () => {
    await show(true)
    expect(host.textContent).toContain('Registry search is off')
    expect(fetchProviders).not.toHaveBeenCalled()
    await act(async () => host.querySelector('button')?.click())
    expect(host.textContent).toContain('provider-local')
    await show(false)
    await show(true)
    expect(host.textContent).toContain('Registry search is off')
    expect(fetchProviders).toHaveBeenCalledTimes(1)
  })
  it('offers only a one-time search when Directory cannot identify its settings', async () => {
    read.mockResolvedValue('missing')
    let rejectSearch!: (error: Error) => void
    fetchProviders.mockReturnValueOnce(
      new Promise((_, reject) => {
        rejectSearch = reject
      }),
    )
    await show(true)
    expect(host.textContent).toBe('Search registry once')
    expect(fetchProviders).not.toHaveBeenCalled()
    const button = host.querySelector('button')
    await act(async () => button?.click())
    expect(host.textContent).toContain('Searching the registry')
    expect(fetchProviders).toHaveBeenCalledTimes(1)
    await act(async () => rejectSearch(new Error('offline')))
    expect(host.textContent).toContain('The workers registry is unreachable')
    expect(fetchProviders).toHaveBeenCalledTimes(1)
    await act(async () => button?.click())
    expect(host.textContent).toContain('provider-local')
    expect(fetchProviders).toHaveBeenCalledTimes(2)
  })
  it.each([
    ['unreadable', 'Could not read Directory settings', 'connection'],
    ['timeout', 'Directory settings timed out', 'reopen'],
    ['invalid', 'Invalid Directory setting', 'Include installable workers'],
  ])(
    'explains %s and waits for a deliberate search',
    async (reason, problem, fix) => {
      read.mockResolvedValue(reason)
      await show(true)
      expect(host.textContent).toContain(problem)
      expect(host.textContent).toContain(fix)
      expect(host.textContent).not.toContain('Registry search is off')
      expect(fetchProviders).not.toHaveBeenCalled()
      await act(async () => host.querySelector('button')?.click())
      expect(fetchProviders).toHaveBeenCalledTimes(1)
      expect(host.textContent).toContain('provider-local')
    },
  )
  it('checks the switch before reusing an automatic result', async () => {
    read.mockResolvedValue('automatic')
    await show(true)
    await show(false)
    await show(true)
    expect(fetchProviders).toHaveBeenCalledTimes(1)
    await show(false)
    read.mockResolvedValue('disabled')
    await show(true)
    expect(host.textContent).toContain('Registry search is off')
    expect(host.textContent).not.toContain('provider-local')
  })
  it('never fetches on a late answer after close', async () => {
    let allow!: (mode: 'automatic') => void
    read.mockReturnValue(
      new Promise<'automatic'>((resolve) => {
        allow = resolve
      }),
    )
    await show(true)
    await show(false)
    await act(async () => allow('automatic'))
    expect(fetchProviders).not.toHaveBeenCalled()
  })
  it('a failed manual search does not arm another request', async () => {
    fetchProviders.mockRejectedValueOnce(new Error('unreachable'))
    await show(true)
    await act(async () => host.querySelector('button')?.click())
    expect(host.textContent).toContain('unreachable')
    await show(false)
    await show(true)
    expect(fetchProviders).toHaveBeenCalledTimes(1)
  })
})
