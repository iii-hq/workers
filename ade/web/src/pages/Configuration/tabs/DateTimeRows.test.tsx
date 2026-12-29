// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import '@/i18n/initialize'
import { LanguageProvider } from '@/i18n/LanguageProvider'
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

const date = 'console-date-format'
const clock = 'console-clock-format'
const metadata = { iii_console: 'date-time' }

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
  const remote: Record<string, string> = { [date]: 'system', [clock]: 'system' }
  let offline = false
  let failWrite = false
  let foreign = false
  const writes: unknown[] = []
  const call = vi.fn(
    async (fn: string, payload: { id: string; value: string }) => {
      if (offline) throw new Error('offline')
      const { id, value } = payload
      if (fn === 'configuration::schema')
        return { id, metadata: foreign ? null : metadata }
      if (fn === 'configuration::get') return { id, value: remote[id] }
      if (fn !== 'configuration::set') throw new Error(fn)
      writes.push(payload)
      if (failWrite) {
        offline = true
        throw new Error('save failed')
      }
      const old_value = remote[id]
      remote[id] = value
      return { old_value, new_value: value }
    },
  )
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  await act(async () =>
    root.render(
      <LanguageProvider>
        <QueryClientProvider client={qc}>
          <ul>
            <DateTimeRows />
          </ul>
        </QueryClientProvider>
      </LanguageProvider>,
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
  expect(writes).toHaveLength(2)
  expect(writes).toContainEqual({ id: date, value: 'dmy-dot' })
  expect(writes).toContainEqual({ id: clock, value: '24h' })
  failWrite = true
  act(() => selects.get('12h')?.('12h'))
  await settle()
  expect(host.querySelector('[role=alert]')).not.toBeNull()
  expect(qc.getQueryData([clock])).toBe('24h')
  offline = false
  failWrite = false
  act(() => selects.get('ymd')?.('ymd'))
  await settle()
  expect(remote[date]).toBe('ymd')
  expect(host.querySelector('[role=alert]')).not.toBeNull()
  // A change in a second browser must survive the clock retry.
  remote[date] = 'dmy'
  act(() => selects.get('12h')?.('12h'))
  await settle()
  expect(remote).toEqual({ [date]: 'dmy', [clock]: '12h' })
  expect(host.querySelector('[role=alert]')).toBeNull()
  const count = writes.length
  foreign = true
  act(() => selects.get('24h')?.('24h'))
  await settle()
  expect(writes).toHaveLength(count)
  expect(host.querySelector('[role=alert]')).not.toBeNull()
})
