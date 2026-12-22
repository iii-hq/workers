// @vitest-environment jsdom
import { act, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { RegistrySearch, useRegistryProviders } from './RegistrySearch'

const { read, fetchProviders } = vi.hoisted(() => ({
  read: vi.fn(),
  fetchProviders: vi.fn(),
}))
vi.mock('@/lib/registry-search', () => ({ automaticRegistrySearch: read }))
vi.mock('@/lib/workers-registry', () => ({
  fetchRegistryProviders: fetchProviders,
}))
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

function View({ open }: { open: boolean }) {
  const registry = useRegistryProviders({ active: open, cache: true })
  if (!open) return null
  if (registry.manual || registry.error)
    return (
      <RegistrySearch
        failed={registry.error}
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
    read.mockReset().mockResolvedValue(false)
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
  it('checks the switch before reusing an automatic result', async () => {
    read.mockResolvedValue(true)
    await show(true)
    await show(false)
    await show(true)
    expect(fetchProviders).toHaveBeenCalledTimes(1)
    await show(false)
    read.mockResolvedValue(false)
    await show(true)
    expect(host.textContent).toContain('Registry search is off')
    expect(host.textContent).not.toContain('provider-local')
  })
  it('never fetches on a late answer after close', async () => {
    let allow!: (enabled: boolean) => void
    read.mockReturnValue(
      new Promise<boolean>((resolve) => {
        allow = resolve
      }),
    )
    await show(true)
    await show(false)
    await act(async () => allow(true))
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
