// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => Promise.reject(new Error('no engine in tests')),
}))

import { forgetAllowedHereForTests, isAllowed } from '@/lib/project-scripts'
import {
  type ScriptRun,
  scriptRunsOf,
  seedScriptRunsForTests,
  startScript,
} from '@/lib/script-runs'
import { ScriptRuns } from './ScriptRuns'

const shop = { id: 'p', folders: ['/w/shop'] }

const run: ScriptRun = {
  jobId: 'j',
  chatId: 'c',
  scriptId: 'check',
  name: 'Check',
  state: 'running',
  startedAtMs: 0,
}
let root: Root
let host: HTMLDivElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: 65_000 })
  sessionStorage.clear()
  localStorage.clear()
  forgetAllowedHereForTests()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  seedScriptRunsForTests([])
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const show = (over: Partial<ScriptRun>) =>
  act(async () => {
    seedScriptRunsForTests([{ ...run, ...over }])
    root.render(
      <TooltipProvider>
        <ScriptRuns chatId="c" />
      </TooltipProvider>,
    )
  })
const tray = () => host.querySelector('[data-script-runs]')?.textContent ?? null
const press = (label: string) =>
  act(async () =>
    host.querySelector<HTMLElement>(`[aria-label="${label}"]`)?.click(),
  )

it('shows a running script with its clock, and a finished one for a minute', async () => {
  await show({})
  expect(tray()).toBe('Check is running1:05')
  expect(host.querySelector('[aria-label="Stop Check"]')).toBeTruthy()
  await show({ state: 'finished', durationMs: 90_000, endedAtMs: 65_000 })
  expect(tray()).toBe('Check finished in 2 min')
  await act(async () => vi.advanceTimersByTime(61_000))
  expect(tray()).toBeNull()
})

it('keeps a failed script with its last lines until it is dismissed', async () => {
  await show({
    state: 'failed',
    durationMs: 12_000,
    exitCode: 2,
    output: '\u001b[31mred\u001b[0m',
    cut: true,
  })
  await act(async () => vi.advanceTimersByTime(600_000))
  expect(tray()).toContain('Check failed after 12 s with exit code 2')
  expect(tray()).toContain('its last lines are missing')
  expect(host.querySelector('[data-script-output]')?.textContent).toBe('red')
  await press('Dismiss Check')
  expect(tray()).toBeNull()
  expect(scriptRunsOf('c')).toEqual([])
})

it('shows what a name hides', async () => {
  await show({ state: 'asking', name: 'Check\u202e\u200b', command: 'make' })
  expect(tray()).toContain('Check⟨U+202E⟩⟨U+200B⟩ runs a command')
})

it('says that nobody knows how a lost script ended', async () => {
  await show({ state: 'lost' })
  expect(tray()).toContain("it isn't known how Check ended")
})

it('asks with the whole command, and takes the yes from its own button only', async () => {
  const script = {
    id: 'new',
    name: 'New',
    command: 'make all',
    on_worktree_create: true,
  }
  const place = async () => ({ cwd: '/w', env: {} })
  const click = (label: string) =>
    act(async () =>
      [...host.querySelectorAll('button')]
        .find((button) => button.textContent === label)
        ?.click(),
    )
  await show({ state: 'finished' })
  const ask = () =>
    act(
      async () =>
        void startScript({
          chatId: 'c',
          project: shop,
          script,
          place,
          holds: true,
        }),
    )
  await ask()
  expect(tray()).toContain('make all')
  expect(tray()).toContain('it also runs by itself in each new worktree')
  expect(tray()).toContain('Nothing goes to the agent before you answer.')
  await click("Don't run")
  expect(tray()).toBeNull()
  expect(isAllowed(shop, script)).toBe(false)
  await ask()
  // It appeared by itself: a click meant for something else doesn't answer it.
  await click('Run')
  expect(isAllowed(shop, script)).toBe(false)
  expect(tray()).toContain('make all')
  await act(async () => vi.advanceTimersByTime(600))
  await click('Run')
  expect(isAllowed(shop, script)).toBe(true)
  // There is no engine here: it was started, and says so.
  expect(tray()).toContain('New did not start')
})
