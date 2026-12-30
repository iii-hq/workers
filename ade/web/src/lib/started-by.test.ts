import { describe, expect, it } from 'vitest'
import {
  schedulePanelRequest,
  startedByChat,
  startedByLabel,
  startedByLine,
} from './started-by'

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

describe('schedulePanelRequest', () => {
  const request = (started_by: unknown) => schedulePanelRequest({ started_by })

  // Prevents: a badge that opens the wrong schedule, or the page for a chat
  // that a worker named `cron` started without one.
  it('opens the schedule by its id, and the page without one', () => {
    expect(
      request({ kind: 'schedule', worker: 'other', name: 'Check', id: 'a1' }),
    ).toEqual({ pageId: 'cron', context: { action: 'saved', id: 'a1' } })
    expect(request({ kind: 'schedule', worker: 'cron', id: ' ' })).toEqual({
      pageId: 'cron',
      context: { action: 'saved' },
    })
  })

  it('is nothing for a chat no schedule started', () => {
    for (const other of [
      undefined,
      null,
      'cron',
      { kind: 'worker', worker: 'cron', id: 'a1' },
      { kind: 'later', worker: 'cron', id: 'a1' },
    ])
      expect(request(other)).toBeUndefined()
    expect(schedulePanelRequest(undefined)).toBeUndefined()
  })
})

describe('startedByLabel', () => {
  // Prevents: a badge without a name, or one for a chat nothing says it of.
  it('names what started the chat, and says nothing without a record', () => {
    const label = (started_by: unknown) => startedByLabel({ started_by })
    expect(label({ kind: 'schedule', name: 'Morning check' })).toBe(
      'From Morning check',
    )
    expect(label({ kind: 'schedule', worker: 'cron' })).toBe('From a schedule')
    expect(label({ kind: 'later', worker: 'reports' })).toBe('From reports')
    expect(label({ kind: 'later' })).toBeUndefined()
    expect(startedByLabel({})).toBeUndefined()
  })
})
