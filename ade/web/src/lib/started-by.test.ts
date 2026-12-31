import { describe, expect, it } from 'vitest'
import { startedByLine } from './started-by'

const line = (started_by: unknown) => startedByLine({ started_by })

describe('startedByLine', () => {
  it('names the schedule, the workflow or the worker', () => {
    expect(
      line({ kind: 'schedule', worker: 'cron', name: 'Morning check' }),
    ).toBe('Started by the schedule “Morning check”')
    expect(line({ kind: 'workflow', worker: 'workflow', id: 'r_1' })).toBe(
      'Started by a workflow',
    )
    expect(
      line({ kind: 'worker', worker: 'reports', name: 'Weekly numbers' }),
    ).toBe('Started by reports: Weekly numbers')
    expect(line({ kind: 'later', worker: 'reports' })).toBe(
      'Started by reports',
    )
  })

  it('takes no worker’s name for a schedule', () => {
    expect(line({ kind: 'worker', worker: 'cron' })).toBe('Started by cron')
  })

  it('says nothing without a record it can read, a schedule’s copied chat included', () => {
    for (const metadata of [
      undefined,
      {},
      { cron_schedule: 'a1' },
      { started_by: 'cron' },
      { started_by: null },
      { started_by: { worker: ' ' } },
      { started_by: { name: 'Morning check' } },
    ])
      expect(startedByLine(metadata)).toBeUndefined()
  })
})
