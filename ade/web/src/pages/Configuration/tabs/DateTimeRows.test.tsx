// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import {
  CONSOLE_CONFIG_QUERY_KEY,
  consoleConfigWriter,
} from '@/hooks/lib/console-config-writer'
import * as config from '@/lib/console-config'
import { DateTimeRows } from './DateTimeRows'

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

it('rebases rapid choices on the engine and reports only current failures', async ({
  onTestFinished,
}) => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  const root = createRoot(host)
  const qc = new QueryClient()
  onTestFinished(() => {
    act(() => root.unmount())
    qc.clear()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })
  let remote: config.ConsoleConfigValue = { tabs: { limit: 5 } }
  qc.setQueryData(CONSOLE_CONFIG_QUERY_KEY, remote)
  vi.spyOn(config, 'fetchConsoleConfigValue').mockImplementation(
    async () => remote,
  )
  const write = vi
    .spyOn(config, 'setConsoleConfigValue')
    .mockImplementation(async (value) => {
      remote = value
    })
  await act(async () =>
    root.render(
      <QueryClientProvider client={qc}>
        <ul>
          <DateTimeRows />
        </ul>
      </QueryClientProvider>,
    ),
  )
  remote = { ...remote, http_port: 3100 }
  write.mockRejectedValueOnce(new Error('busy'))
  await act(async () => {
    selects.get('mdy')?.('mdy')
    selects.get('dmy-dot')?.('dmy-dot')
    selects.get('24h')?.('24h')
    await consoleConfigWriter(qc).whenIdle()
  })
  expect(remote).toEqual({
    tabs: { limit: 5 },
    http_port: 3100,
    dateTime: { date: 'dmy-dot', clock: '24h' },
  })
  expect(host.querySelector('[role=alert]')).toBeNull()
  write.mockRejectedValueOnce(new Error('unavailable'))
  await act(async () => {
    selects.get('12h')?.('12h')
    await consoleConfigWriter(qc).whenIdle()
  })
  expect(host.querySelector('[role=alert]')).not.toBeNull()
  expect(qc.getQueryData(CONSOLE_CONFIG_QUERY_KEY)).toEqual(remote)
})
