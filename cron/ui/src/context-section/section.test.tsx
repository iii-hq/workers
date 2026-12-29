// @vitest-environment jsdom

import type { ContextSectionObserver, ContextSectionSummary, Host } from '@iii-dev/console-ui'
import { act, type ReactElement, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { registerSchedulesSection, SchedulesSection } from '.'
;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

// The console serves its components through its import map; the package throws
// when loaded directly.
vi.mock('@iii-dev/console-ui', async () => ({
  uiClasses: (await import('@iii-dev/console-ui/ui-classes')).default,
  StatusDot: ({ tone }: { tone?: string }) => <span data-dot={tone} />,
  Switch: (props: Record<string, unknown>) => <input type="checkbox" {...props} />,
  Tooltip: ({ children }: { children: ReactNode }) => <>{children}</>,
  TooltipTrigger: ({ render }: { render: ReactElement }) => render,
  TooltipContent: () => null,
}))

const row = (id: string, chat: string | undefined, over: Record<string, unknown> = {}) => ({
  id,
  origin: 'saved',
  name: `Schedule ${id}`,
  expression: '0 */30 * * * *',
  timezone: 'UTC',
  description: { kind: 'every', every_ms: 1_800_000, phase_ms: 0 },
  enabled: true,
  next_at: Date.now() + 11.5 * 60_000,
  running: 0,
  target: { agent: { chat } },
  ...over,
})

let schedules: unknown[]
let answers: Record<string, () => Promise<unknown>>
let handlers: Record<string, () => void>
let observed: { source: unknown; target: string }[]
let summary: ContextSectionSummary | undefined
const call = vi.fn((fn: string, _payload?: Record<string, unknown>) => {
  const answer = answers[fn]
  return answer ? answer() : Promise.reject(new Error(`unexpected ${fn}`))
})
const iii = {
  browserId: 'tab',
  call,
  on: (id: string, handler: () => void) => {
    handlers[id] = handler
    return () => delete handlers[id]
  },
  observe: (source: unknown, target: string) => {
    const entry = { source, target }
    observed.push(entry)
    return () => observed.splice(observed.indexOf(entry), 1)
  },
} as unknown as Host['iii']

let root: Root
let view: HTMLElement
beforeEach(() => {
  schedules = []
  handlers = {}
  observed = []
  summary = undefined
  answers = {
    'cron::schedules::list': () => Promise.resolve({ store: 'ready', schedules }),
    'cron::schedules::run': () => Promise.resolve({ run: {} }),
    'cron::schedules::pause': () => Promise.resolve({}),
    'cron::schedules::resume': () => Promise.resolve({}),
  }
  call.mockClear()
  view = document.createElement('div')
  document.body.append(view)
  root = createRoot(view)
})
afterEach(() => {
  act(() => root.unmount())
  view.remove()
})

const setSummary = (next: ContextSectionSummary) => {
  summary = next
}
const render = (
  sessionId = 'main',
  { active = true, isStreaming = false, ...more }: Partial<Parameters<typeof SchedulesSection>[0]> = {},
) =>
  act(async () => {
    root.render(
      <SchedulesSection
        iii={iii}
        sessionId={sessionId}
        active={active}
        isStreaming={isStreaming}
        setSummary={setSummary}
        {...more}
      />,
    )
  })
const names = () => [...view.querySelectorAll('.cron-ctx-name')].map((name) => name.textContent)
const control = (label: string) => view.querySelector(`[aria-label="${label}"]`) as HTMLElement
const reads = () => call.mock.calls.filter(([fn]) => fn === 'cron::schedules::list').length
const click = (label: string) => act(async () => control(label).click())

describe('the Schedules section', () => {
  it('lists the schedules that write into this chat, and no others', async () => {
    schedules = [
      row('chosen', 'main'),
      row('elsewhere', 'other'),
      row('no-chat-named', undefined, { target: { agent: { model: 'm' } } }),
      row('function', undefined, { target: { function_id: 'backup::run' } }),
      row('own', 'main'),
    ]
    await render()
    expect(names()).toEqual(['Schedule chosen', 'Schedule own'])
    expect(view.textContent).toContain('Every 30 min · next in 12m')
    expect(summary).toMatchObject({ count: 2, empty: false, brief: 'next in 12m' })
  })

  it('is left out of a chat no schedule writes into', async () => {
    schedules = [row('elsewhere', 'other')]
    await render()
    expect(summary).toMatchObject({ count: 0, empty: true })
    expect(view.textContent).toBe('')
  })

  it("never shows one chat's schedules under another", async () => {
    schedules = [row('a', 'main'), row('b', 'other')]
    await render('main')
    let answer: (value: unknown) => void = () => {}
    answers['cron::schedules::list'] = () => new Promise((resolve) => (answer = resolve))
    await render('other')
    expect(names()).toEqual([])
    await act(async () => answer({ store: 'ready', schedules }))
    expect(names()).toEqual(['Schedule b'])
  })

  it('runs one now, pauses it and resumes it', async () => {
    schedules = [row('a', 'main')]
    await render()
    await click('Run Schedule a now')
    expect(call).toHaveBeenCalledWith('cron::schedules::run', { id: 'a' })

    schedules = [row('a', 'main', { enabled: false, next_at: undefined })]
    await click('Schedule a')
    expect(call).toHaveBeenCalledWith('cron::schedules::pause', { id: 'a' })
    // What the worker says afterwards is what shows.
    expect(view.textContent).toContain('Every 30 min · paused')

    await click('Schedule a')
    expect(call).toHaveBeenCalledWith('cron::schedules::resume', { id: 'a' })
  })

  it('says why the worker refused, beside that schedule', async () => {
    schedules = [row('a', 'main', { enabled: false }), row('b', 'main')]
    answers['cron::schedules::resume'] = () => Promise.reject(new Error('it never fires again'))
    await render()
    await click('Schedule a')
    const [a, b] = [...view.querySelectorAll('[role="status"]')]
    expect(a?.textContent).toContain('it never fires again')
    expect(b?.textContent).toBe('')
    expect((control('Schedule a') as HTMLInputElement).checked).toBe(false)
  })

  it('cannot start a second run of one that is running', async () => {
    schedules = [row('a', 'main', { running: 1 })]
    await render()
    expect(control('Run Schedule a now').getAttribute('aria-disabled')).toBe('true')
    await click('Run Schedule a now')
    expect(call).not.toHaveBeenCalledWith('cron::schedules::run', expect.anything())
    expect(view.querySelector('[data-dot]')?.getAttribute('data-dot')).toBe('accent')
    expect(summary).toMatchObject({ live: '1 running' })
  })

  it('says that a run failed, folded too', async () => {
    schedules = [row('a', 'main', { last: { status: 'failed', error: 'no such model' } })]
    await render()
    expect(view.querySelector('[data-dot]')?.getAttribute('data-dot')).toBe('alert')
    expect(view.textContent).toContain('Last run failed: no such model')
    expect(summary).toMatchObject({ tone: 'alert', brief: '1 failed · next in 12m' })
  })

  it('reads again when a schedule changes or one of its own runs, not for other runs', async () => {
    schedules = [row('a', 'main'), row('elsewhere', 'other')]
    await render()
    expect(observed.map((entry) => entry.source)).toEqual([
      { function_id: 'cron::on-schedule-changed' },
      { function_id: 'cron::on-run', filters: { 'input.schedule_id': { $in: ['a'] } } },
    ])
    const before = reads()
    schedules = [row('a', 'main', { name: 'Renamed' })]
    await act(async () => Object.values(handlers)[0]?.())
    expect(reads()).toBe(before + 1)
    expect(names()).toEqual(['Renamed'])
  })

  it('keeps the newest answer when an older one comes after it', async () => {
    schedules = [row('a', 'main')]
    await render()
    const waiting: ((value: unknown) => void)[] = []
    answers['cron::schedules::list'] = () => new Promise((resolve) => waiting.push(resolve))
    const event = Object.values(handlers)[0]
    await act(async () => event?.())
    await act(async () => event?.())
    const paused = { store: 'ready', schedules: [row('a', 'main', { enabled: false })] }
    await act(async () => waiting[1]?.(paused))
    await act(async () => waiting[0]?.({ store: 'ready', schedules: [row('a', 'main')] }))
    expect(view.textContent).toContain('paused')
  })

  it('does not observe anew because another one runs next', async () => {
    schedules = [row('a', 'main'), row('b', 'main')]
    await render()
    const before = [...observed]
    schedules = [row('b', 'main'), row('a', 'main')]
    await act(async () => Object.values(handlers)[0]?.())
    expect(names()).toEqual(['Schedule b', 'Schedule a'])
    expect(observed).toHaveLength(before.length)
    expect(observed.every((entry, index) => entry === before[index])).toBe(true)
  })

  it('reads nothing while the panel is out of sight, and again when it is back', async () => {
    schedules = [row('a', 'main')]
    await render('main', { active: false })
    expect(reads()).toBe(0)
    expect(observed).toEqual([])
    await render('main', { active: true })
    expect(reads()).toBe(1)
    expect(names()).toEqual(['Schedule a'])
  })

  it('reads again when a turn starts or ends', async () => {
    await render()
    const before = reads()
    await render('main', { isStreaming: true })
    expect(reads()).toBe(before + 1)
  })

  it('says when the schedules cannot be read, and keeps the last ones', async () => {
    schedules = [row('a', 'main')]
    await render()
    answers['cron::schedules::list'] = () => Promise.reject(new Error('timed out'))
    await act(async () => Object.values(handlers)[0]?.())
    expect(names()).toEqual(['Schedule a'])
    expect(view.textContent).toContain('Could not read the schedules: timed out')
  })

  it('is not left out when the first read fails', async () => {
    answers['cron::schedules::list'] = () => Promise.reject(new Error('timed out'))
    await render()
    expect(summary).toMatchObject({ count: 0, empty: false })
    expect(view.textContent).toContain('timed out')
  })

  it('says that one waits for its limit, and runs it anyway when asked', async () => {
    const until = Date.now() + 119.5 * 60_000
    schedules = [
      row('a', 'main', {
        waiting: { reason: 'limit', since: 1, until, provider_named: true, passed: 3 },
        last: { status: 'failed', error: 'limit' },
      }),
    ]
    await render()
    expect(view.querySelector('.cron-ctx-line')?.textContent).toMatch(/^Waits for the limit, goes on at /)
    expect(view.querySelector('[data-dot]')?.getAttribute('data-dot')).toBe('warn')
    // It is not a failure any more: it goes on by itself.
    expect(summary).toMatchObject({ brief: 'next in 2h', tone: undefined })
    await click('Run Schedule a now anyway')
    expect(call).toHaveBeenCalledWith('cron::schedules::run', { id: 'a' })
  })

  it('shows the question wait in the chat while the run is in progress', async () => {
    schedules = [row('a', 'main', { running: 1, waiting: { reason: 'answer', run_id: 'r1' } })]
    await render()
    expect(view.querySelector('.cron-ctx-line')?.textContent).toMatch(
      /^Waits until the question in its chat is answered · /,
    )
    expect(control('Run Schedule a now').getAttribute('aria-disabled')).toBe('true')
    await click('Run Schedule a now')
    expect(call).not.toHaveBeenCalledWith('cron::schedules::run', expect.anything())
  })

  it('has a run that waits on its way tried again', async () => {
    const waiting = { reason: 'provider_away', until: Date.now() + 119.5 * 60_000, provider_named: false, run_id: 'r1' }
    schedules = [row('a', 'main', { running: 1, waiting })]
    await render()
    expect(view.querySelector('[data-dot]')?.getAttribute('data-dot')).toBe('warn')
    await click('Try Schedule a again now')
    expect(call).toHaveBeenCalledWith('cron::schedules::run', { id: 'a' })
  })

  it('leads to the page and to the editor of one of them', async () => {
    schedules = [row('a', 'main')]
    await render()
    expect(view.querySelector('[aria-label="Edit Schedule a"]')).toBeNull()
    const openPage = vi.fn()
    await render('main', { openPage })
    await click('Edit Schedule a')
    await act(async () => (view.querySelector('.cron-ctx-manage') as HTMLElement).click())
    expect(openPage.mock.calls).toEqual([['a'], []])
  })

  describe('with the reminders of the chat’s agent', () => {
    const reminder = (id: string, over: Partial<ContextSectionObserver> = {}): ContextSectionObserver => ({
      id,
      functionId: 'cron::on-tick',
      label: `Reminder ${id}`,
      args: { expression: '0 */30 * * * *' },
      ended: false,
      removable: true,
      events: 2,
      ...over,
    })
    const tick = (id: string, over: Record<string, unknown> = {}) =>
      row(id, undefined, { origin: 'chat', target: undefined, ...over })

    it('lists both in one place, what has ended last', async () => {
      schedules = [row('a', 'main'), tick('r'), tick('of-another-chat')]
      await render('main', { observers: [reminder('old', { ended: true, removable: false }), reminder('r')] })
      expect(names()).toEqual(['Schedule a', 'Reminder r', 'Reminder old'])
      expect(view.textContent).toContain('Every 30 minutes · ended')
      expect(summary).toMatchObject({ count: 3, empty: false, observers: true })
      expect(view.querySelector('[aria-label="Remove Reminder old"]')).toBeNull()
    })

    it('says when one comes next, and reads again once that has passed', async () => {
      vi.useFakeTimers()
      try {
        schedules = [tick('r', { next_at: Date.now() + 11.5 * 60_000 })]
        await render('main', { observers: [reminder('r')] })
        expect(view.textContent).toContain('Every 30 min · next in 12m')
        expect(summary).toMatchObject({ brief: 'next in 12m' })
        const before = reads()
        schedules = [tick('r', { next_at: Date.now() + 41.5 * 60_000 })]
        await act(() => vi.advanceTimersByTimeAsync(12 * 60_000))
        expect(reads()).toBe(before + 1)
        expect(view.textContent).toContain('next in 30m')
      } finally {
        vi.useRealTimers()
      }
    })

    it('still shows them when the worker cannot be asked', async () => {
      answers['cron::schedules::list'] = () => Promise.reject(new Error('timed out'))
      await render('main', { observers: [reminder('r'), reminder('odd', { args: {} })] })
      expect(names()).toEqual(['Reminder r', 'Reminder odd'])
      expect(view.textContent).toContain('At a set time')
      expect(summary).toMatchObject({ observers: true })
    })

    it("opens and removes one through the console's own dialogs", async () => {
      const openObserver = vi.fn()
      const removeObserver = vi.fn()
      await render('main', { observers: [reminder('r')], openObserver, removeObserver })
      const open = view.querySelector('[aria-label^="Show Reminder r"]') as HTMLElement
      await act(async () => open.click())
      await click('Remove Reminder r')
      expect(openObserver).toHaveBeenCalledWith('r')
      expect(removeObserver).toHaveBeenCalledWith('r')
      expect(call.mock.calls.every(([fn]) => fn === 'cron::schedules::list')).toBe(true)
    })

    it('folds all but the latest that ended, and never what still comes', async () => {
      const ended = [1, 2, 3, 4, 5, 6].map((n) => reminder(`old ${n}`, { ended: true, removable: false }))
      const live = [1, 2, 3, 4, 5].map((n) => reminder(`live ${n}`))
      await render('main', { observers: [...live, ...ended] })
      expect(names()).toHaveLength(8)
      expect(names().slice(5)).toEqual(['Reminder old 6', 'Reminder old 5', 'Reminder old 4'])
      expect(summary).toMatchObject({ count: 11 })
      await act(async () => (view.querySelector('.cron-ctx-more') as HTMLElement).click())
      expect(names()).toHaveLength(11)
      // One more is no reason for a button.
      await render('main', { observers: ended.slice(0, 4) })
      expect(names()).toHaveLength(4)
      expect(view.querySelector('.cron-ctx-more')).toBeNull()
    })

    it('lists a one-time reminder too, by the time it says itself', async () => {
      const at = Date.now() + 179.5 * 60_000
      const timer = (id: string, over: Partial<ContextSectionObserver> = {}) =>
        reminder(id, { functionId: 'harness::on-timer', args: { at }, ...over })
      await render('main', { observers: [timer('due'), timer('gone', { ended: true })] })
      const lines = [...view.querySelectorAll('.cron-ctx-line')].map((line) => line.textContent)
      expect(lines[0]).toMatch(/^Once, .+ · next in 3h$/)
      expect(lines[1]).toMatch(/^Once, .+ · ended$/)
      expect(summary).toMatchObject({ brief: 'next in 3h' })
    })

    it('says UTC beside a time of day that only the expression tells', async () => {
      await render('main', { observers: [reminder('old', { ended: true, args: { expression: '0 0 9 * * *' } })] })
      expect(view.textContent).toContain('Every day at 09:00 UTC · ended')
    })
  })

  it('stands after the project, and nowhere on an older console', () => {
    const registerContextSection = vi.fn(() => () => {})
    registerSchedulesSection({ iii, chat: { registerContextSection } } as unknown as Host)
    expect(registerContextSection).toHaveBeenCalledWith(
      expect.objectContaining({
        id: 'cron-schedules',
        title: 'Schedules',
        order: 860,
        observes: ['cron::on-tick', 'harness::on-timer'],
      }),
    )
    expect(registerSchedulesSection({ iii, chat: {} } as unknown as Host)).toBeUndefined()
    expect(registerSchedulesSection({ iii } as unknown as Host)).toBeUndefined()
  })
})
