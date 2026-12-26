// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { PageCommand } from '@/types/injectable-ui'
import { SnoozedLine } from './SnoozeMenu'
import { useSnoozeCommands } from './use-snooze-commands'

const HOUR = 3_600_000
const NOW = new Date(2026, 3, 8, 10).getTime()

let root: Root
let host: HTMLElement
let commands: readonly PageCommand[]
const register = vi.fn((next: readonly PageCommand[]) => {
  commands = next
  return () => {
    commands = []
  }
})
const api = { register }
const snooze = { available: true, snooze: vi.fn(), wake: vi.fn() }

function Chat({
  chat = { id: 'a' },
  asleep = false,
  available = true,
}: Partial<Parameters<typeof useSnoozeCommands>[0]> & { available?: boolean }) {
  useSnoozeCommands({
    commands: api,
    snooze: { ...snooze, available },
    chat,
    asleep,
  })
  return null
}
const render = (props: Parameters<typeof Chat>[0] = {}) =>
  act(async () => root.render(<Chat {...props} />))
const offered = () =>
  commands.filter((c) => c.enabled?.() !== false).map((c) => c.title)
const run = (title: string) => commands.find((c) => c.title === title)?.run()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.setSystemTime(NOW)
  vi.clearAllMocks()
  commands = []
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('snoozes the open chat from the palette, counted from the click', async () => {
  await render()
  expect(offered()).toEqual([
    'Snooze chat: In 1 hour',
    'Snooze chat: In 3 hours',
    'Snooze chat: This evening',
    'Snooze chat: Tomorrow',
    'Snooze chat: Next week',
    'Snooze chat: Indefinitely',
    'Snooze chat: Custom…',
  ])
  vi.setSystemTime(NOW + 600_000)
  run('Snooze chat: In 1 hour')
  expect(snooze.snooze).toHaveBeenCalledExactlyOnceWith(['a'], {
    until: NOW + 600_000 + HOUR,
  })
  expect(register).toHaveBeenCalledOnce()
})

it('drops "This evening" when it has begun', async () => {
  await render()
  vi.setSystemTime(NOW + 9 * HOUR)
  await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)))
  expect(offered()).not.toContain('Snooze chat: This evening')
})

it('offers a sleeping chat only to be woken', async () => {
  await render({ asleep: true })
  expect(offered()).toEqual(['Wake chat now'])
  run('Wake chat now')
  expect(snooze.wake).toHaveBeenCalledExactlyOnceWith(['a'])
})

it('offers nothing for a draft, a sub-agent, an open approval, or without snooze', async () => {
  for (const chat of [
    { id: 'a', draft: true },
    { id: 'a', parentId: 'b' },
    { id: 'a', needsYou: 'approval' as const },
    null,
  ]) {
    await render({ chat })
    expect(offered()).toEqual([])
  }
  await render({ available: false })
  expect(commands).toEqual([])
})

it('says above the composer how long the chat sleeps, with the way out', async () => {
  const onWake = vi.fn()
  const line = (until?: number) =>
    act(async () =>
      root.render(<SnoozedLine snooze={{ at: 1, until }} onWake={onWake} />),
    )
  await line(NOW + 3 * HOUR)
  expect(host.textContent).toBe('Snoozed, 3h left·Wake now')
  vi.setSystemTime(NOW + HOUR)
  await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)))
  expect(host.textContent).toContain('2h left')
  await line()
  expect(host.textContent).toBe('Snoozed·Wake now')
  await act(async () => host.querySelector('button')?.click())
  expect(onWake).toHaveBeenCalledOnce()
})
