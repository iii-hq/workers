// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { type DiscoveryStatus, parseProviderList } from '@/lib/models-catalog'
import { XaiDiscoveryStatus } from './XaiDiscoveryStatus'

const refresh = vi.fn(async (_id?: string) => {})
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true
const billing: DiscoveryStatus = {
  outcome: 'billing',
  http_status: 403,
  code: 'permission-denied',
  stale: false,
  checked_at_ms: 1,
}
const xai = (discovery = billing) => ({
  id: 'xai',
  display_name: 'xAI',
  available: true,
  configured: true,
  supports_model_listing: true,
  discovery,
})
const container = document.createElement('div')
document.body.append(container)
let root = createRoot(container)
afterEach(() => {
  act(() => root.unmount())
  root = createRoot(container)
  vi.clearAllMocks()
})

const render = (status: DiscoveryStatus) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <XaiDiscoveryStatus status={status} onRetry={() => refresh('xai')} />
      </TooltipProvider>,
    ),
  )
const retryButton = () => {
  const retry = [...container.querySelectorAll('button')].find(
    (button) => button.textContent === 'Check again',
  )
  if (!retry) throw new Error('Missing retry')
  return retry
}

describe('what the last look for xAI models found', () => {
  it('shows billing, a fixed safe link and collapsed details', async () => {
    await render(billing)
    expect(container.textContent).toContain('Credits or spending limit')
    expect(container.querySelector('details')?.open).toBe(false)
    expect(container.querySelector('details')?.textContent).toContain(
      'HTTP 403 / permission-denied',
    )
    const link = container.querySelector('a')
    if (!link) throw new Error('Missing safe link')
    expect(link.href).toBe('https://console.x.ai/')
    expect(link.rel).toContain('noopener')
  })

  it('looks again at xAI only, then clears the warning and says so', async () => {
    let finish!: () => void
    refresh.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve
        }),
    )
    await render(billing)
    const retry = retryButton()
    await act(async () => retry.click())
    expect(refresh).toHaveBeenCalledWith('xai')
    expect(retry.disabled).toBe(true)
    expect(retry.textContent).toBe('Checking…')
    await render({ outcome: 'success', stale: false, checked_at_ms: 2 })
    await act(async () => finish())
    expect(container.textContent).not.toContain('Credits or spending limit')
    expect(container.textContent).toContain('xAI models updated.')
  })

  it('tells an empty answer from one kept from before', async () => {
    await render({ outcome: 'empty', stale: false, checked_at_ms: 3 })
    expect(container.textContent).toContain('The lookup finished')
    await render({ outcome: 'unavailable', stale: true, checked_at_ms: 4 })
    expect(container.textContent).toContain('Previous catalog')
  })

  it('retains the real reason when retry fails without exposing the thrown message', async () => {
    refresh.mockRejectedValueOnce(
      new Error('sk-PRIVATE https://private.invalid'),
    )
    await render(billing)
    const retry = retryButton()
    await act(async () => retry.click())
    expect(container.textContent).toContain('Credits or spending limit')
    expect(container.textContent).toContain(
      'The last diagnostic has been kept.',
    )
    expect(container.textContent).not.toContain('PRIVATE')
    expect(retry.disabled).toBe(false)
  })

  it('drops unknown technical codes and upstream strings at the UI boundary', () => {
    const parsed = parseProviderList([
      {
        ...xai(),
        discovery: {
          ...billing,
          code: 'sk-PRIVATE https://private.invalid',
          message: 'team-PRIVATE',
        },
      },
    ])
    expect(JSON.stringify(parsed)).not.toContain('PRIVATE')
    expect(parsed[0].discovery?.code).toBeUndefined()
  })
})
