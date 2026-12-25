// @vitest-environment jsdom
// D-185: Run now said nothing: neither that it ran, nor how it ended.
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', async () => {
  const { createElement } = await import('react')
  const button = ({ children, label, onClick }: { children?: ReactNode; label?: string; onClick?: () => void }) => createElement('button', { type: 'button', onClick, 'aria-label': label }, children)
  const known: Record<string, unknown> = { Button: button, IconButton: button, useConfirm: () => ({}), usePaneState: (_: string, first: unknown) => [first, () => undefined] }
  return new Proxy(known, { get: (t, k) => (k === 'then' ? undefined : (t[k as string] ?? (() => null))), has: (_, k) => k !== 'then' })
})
vi.mock('@iii-dev/native-ui-web/parts', () => ({ Chart: () => null }))
import { ScheduleDetail, SchedulesView, useSchedules } from './schedules'
import type { ActivitySummary } from './types'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const NOW = new Date(2030, 0, 2, 14, 0).getTime()
const HOUR = 3_600_000
const clock = { timezone: 'UTC', now: NOW, offsets: [{ from: 0, seconds: 0 }] }
/** A worker's housekeeping: no event of the cron worker tells of its runs. */
const sweep = {
  id: 'w', origin: 'code', internal: true, owner: { kind: 'worker', name: 'workflow' }, target: { function_id: 'workflow::sweep' }, expression: '0 */5 * * * *', timezone: 'UTC',
  description: { kind: 'every', every_ms: 300_000, phase_ms: 0 }, per_day: 288, enabled: true, next_at: NOW + HOUR, since: 0, fires: 3, failed: 0,
}
const activity = { id: 'default:cron:schedule:w', provider: 'cron', project_id: null, capabilities: ['run'] } as unknown as ActivitySummary
const none = () => undefined

let runs: Record<string, unknown>[]
let ran: (activityId: string) => void
const host = {
  iii: {
    browserId: 'tab',
    call: async (id: string) => (id === 'cron::schedules::list' ? { clock, schedules: [sweep] } : id === 'cron::runs::list' ? { runs } : null),
    on: () => none,
    observe: () => none,
    addConnectionStateListener: (heard: (state: string) => void) => {
      heard('connected')
      return none
    },
  },
} as unknown as Host

function Page() {
  const schedules = useSchedules(host)
  ran = schedules.ran
  const of = { activities: [activity], projectName: () => null, onAsk: none, onOpenConversation: none }
  return (
    <>
      <SchedulesView {...of} data={schedules} project={null} search="" sort="next" selectedId={null} onSelect={none} onNewWork={none} onClear={none} line={null} narrow={false} tight={false} />
      {schedules.data?.rows[0] && <ScheduleDetail {...of} host={host} row={schedules.data.rows[0]} all={schedules.data} activity={activity} layout="side" line={null} onClose={none} onOpen={none} onChanged={none} />}
    </>
  )
}

let box: HTMLElement
let root: Root
beforeEach(() => {
  vi.useFakeTimers({ now: NOW })
  box = document.createElement('div')
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
})

it('Run now says it started, then how it ended, with no event to tell of it', async () => {
  runs = [{ id: '0', status: 'ok', scheduled_at: NOW - HOUR, started_at: NOW - HOUR, took_ms: 12 }]
  await act(async () => root.render(<Page />))
  await act(async () => box.querySelector<HTMLButtonElement>('.cp-sc-row.is-fold')?.click())
  const lastRun = () => box.querySelector('.cp-sc-row:not(.is-fold) .cp-sc-dot')?.parentElement?.textContent ?? null
  const listed = () => [...box.querySelectorAll('.cp-scd-at')].map((run) => run.textContent?.split(' · ')[1])
  // Its runs are not read for the list, which does not say that it never ran.
  expect([lastRun(), box.textContent?.includes('Not yet')]).toEqual([null, false])
  expect(listed()).toEqual(['Passed'])

  const byHand = { id: '1', started_at: NOW }
  runs = [{ ...byHand, status: 'sent' }, ...runs]
  await act(async () => ran(activity.id))
  expect(lastRun()).toContain('Started')
  expect(listed()).toEqual(['Started', 'Passed'])

  runs = [{ ...byHand, status: 'failed', error: 'no such table: orders', took_ms: 40 }, ...runs.slice(1)]
  await act(async () => void (await vi.advanceTimersByTimeAsync(3000)))
  expect(lastRun()).toContain('Failed')
  expect(listed()).toEqual(['Failedno such table: orders', 'Passed'])
})

it('in a narrow column the buttons of a detail go to a second line, whole (D-254)', async () => {
  runs = []
  await act(async () => root.render(<Page />))
  expect([...box.querySelectorAll('.cp-det-f > button')].map((b) => b.textContent)).toContain('Run now')
  const { process } = globalThis as unknown as { process: { cwd(): string; getBuiltinModule(n: string): { readFileSync(p: string, e: string): string } } }
  const css = process.getBuiltinModule('node:fs').readFileSync(`${process.cwd()}/styles.css`, 'utf8')
  // The schedule's and the confirmation's; and the work's.
  for (const foot of ['cp-det-f', 'cp-ui-dt-foot']) expect(css, foot).toMatch(new RegExp(`\\] \\.${foot} \\{[^}]*flex-wrap: wrap;`))
})
