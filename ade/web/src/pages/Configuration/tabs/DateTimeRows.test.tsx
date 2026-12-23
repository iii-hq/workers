// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { DateTimeRows } from './DateTimeRows'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
const selects = vi.hoisted(() => new Map<string, (value: string) => void>())
vi.mock('@/components/shadcn/select', () => ({
  Select: ({
    items,
    onValueChange,
  }: {
    items: { value: string }[]
    onValueChange: (value: string) => void
  }) => {
    for (const { value } of items) selects.set(value, onValueChange)
    return null
  },
  SelectTrigger: () => null,
  SelectValue: () => null,
  SelectContent: () => null,
  SelectItem: () => null,
}))

it('saves only display settings and keeps the confirmed choice when both save and refresh fail', async ({
  onTestFinished,
}) => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  const qc = new QueryClient({ defaultOptions: { queries: { retryDelay: 0 } } })
  onTestFinished(() => {
    act(() => root.unmount())
    qc.clear()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })
  let remote = { date: 'system', clock: 'system' }
  let offline = false
  let failWrite = false
  const writes: unknown[] = []
  const call = vi.fn(
    async (fn: string, payload: { id: string; value: typeof remote }) => {
      if (offline) throw new Error('offline')
      if (fn === 'configuration::get') return { value: remote }
      writes.push(payload)
      if (failWrite) {
        offline = true
        throw new Error('save failed')
      }
      remote = payload.value
      return {}
    },
  )
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  await act(async () =>
    root.render(
      <QueryClientProvider client={qc}>
        <ul>
          <DateTimeRows />
        </ul>
      </QueryClientProvider>,
    ),
  )
  async function settle() {
    await act(async () => {
      await vi.waitFor(() => expect(qc.isMutating() + qc.isFetching()).toBe(0))
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
  }
  await settle()
  act(() => {
    selects.get('dmy-dot')?.('dmy-dot')
    selects.get('24h')?.('24h')
  })
  await settle()
  expect(writes).toEqual([
    { id: 'console-date-time', value: { date: 'dmy-dot', clock: 'system' } },
    { id: 'console-date-time', value: { date: 'dmy-dot', clock: '24h' } },
  ])
  failWrite = true
  act(() => selects.get('12h')?.('12h'))
  await settle()
  expect(host.querySelector('[role=alert]')).not.toBeNull()
  expect(qc.getQueryData(['console-date-time'])).toEqual({
    date: 'dmy-dot',
    clock: '24h',
  })
  offline = false
  failWrite = false
  act(() => selects.get('12h')?.('12h'))
  await settle()
  expect(remote).toEqual({ date: 'dmy-dot', clock: '12h' })
  expect(host.querySelector('[role=alert]')).toBeNull()
  const count = writes.length
  remote = Object.assign({}, remote, {
    allowed_origins: ['https://example.org'],
  })
  act(() => selects.get('24h')?.('24h'))
  await settle()
  expect(writes).toHaveLength(count)
  expect(host.querySelector('[role=alert]')).not.toBeNull()
})
