import { describe, expect, it } from 'vitest'
import { startedByChat, startedByLine } from './started-by'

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

  it('names a chat by its id and the title it had, never as a worker', () => {
    const chat = (started_by: unknown) => startedByChat({ started_by })
    expect(
      chat({ kind: 'session', session_id: 's_1', name: 'Fix login bug' }),
    ).toEqual({ sessionId: 's_1', title: 'Fix login bug' })
    expect(chat({ kind: 'session', session_id: 's_1' })).toEqual({
      sessionId: 's_1',
    })
    const unnamed = { kind: 'session', worker: 'harness' }
    expect(chat(unnamed)).toBeUndefined()
    expect(line(unnamed)).toBe('Started by another chat')
    for (const other of [
      undefined,
      null,
      's_1',
      { kind: 'worker', worker: 'reports', session_id: 's_1' },
    ])
      expect(chat(other)).toBeUndefined()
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
