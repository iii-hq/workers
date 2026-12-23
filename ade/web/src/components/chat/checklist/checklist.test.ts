import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import {
  type Checklist,
  checklistProgress,
  checklistRefreshKey,
  checklistShown,
  checklistTitle,
  isTodoCall,
  withChecklistMarkers,
} from './checklist'

function todo(
  id: string,
  items: unknown[] | undefined,
  extra: Partial<FunctionCallMessage> = {},
): FunctionCallMessage {
  return {
    id,
    role: 'function-call',
    functionId: 'harness::todo',
    input: items === undefined ? undefined : { items },
    createdAt: 10,
    ...extra,
  }
}

const user = (id: string, createdAt = 5): Message => ({
  id,
  role: 'user',
  content: id,
  createdAt,
})

const reply = (id: string): Message => ({
  id,
  role: 'assistant',
  content: id,
  createdAt: 5,
})

const step = { label: 'A', status: 'pending' } as const

describe('isTodoCall', () => {
  it('knows both spellings and nothing else', () => {
    expect(isTodoCall(todo('a', []))).toBe(true)
    expect(isTodoCall(todo('a', [], { functionId: 'harness__todo' }))).toBe(
      true,
    )
    expect(isTodoCall(todo('a', [], { functionId: 'harness::status' }))).toBe(
      false,
    )
    expect(isTodoCall(user('u'))).toBe(false)
  })
})

describe('checklistRefreshKey', () => {
  it('names the last todo call and whether it settled', () => {
    expect(checklistRefreshKey([user('u')])).toBe('')
    expect(
      checklistRefreshKey([todo('a', []), todo('b', [], { running: true })]),
    ).toBe('b:running')
    expect(checklistRefreshKey([todo('a', []), reply('r')])).toBe('a:done')
  })
})

describe('checklistProgress', () => {
  it('counts, finds the current step and groups in first-appearance order', () => {
    const list: Checklist = {
      items: [
        { label: 'loose', status: 'completed' },
        { label: 'b1', status: 'completed', group: 'Build' },
        { label: 't1', status: 'pending', group: 'Test' },
        { label: 'b2', status: 'in_progress', group: 'Build' },
        { label: 'loose 2', status: 'pending' },
      ],
    }
    const p = checklistProgress(list)
    expect(p.total).toBe(5)
    expect(p.completed).toBe(2)
    expect(p.current?.label).toBe('b2')
    expect(
      p.groups.map((g) => [
        g.name,
        g.items.map((i) => i.label),
        g.completed,
        g.total,
      ]),
    ).toEqual([
      [undefined, ['loose', 'loose 2'], 1, 2],
      ['Build', ['b1', 'b2'], 1, 2],
      ['Test', ['t1'], 0, 1],
    ])
  })

  it('falls back to the first pending step, then to none', () => {
    expect(
      checklistProgress({
        items: [
          { label: 'x', status: 'completed' },
          { label: 'y', status: 'pending' },
        ],
      }).current?.label,
    ).toBe('y')
    expect(
      checklistProgress({
        items: [{ label: 'x', status: 'completed' }],
      }).current,
    ).toBeNull()
  })
})

describe('checklistShown', () => {
  it('shows a list with an open step and hides a finished one or none', () => {
    expect(checklistShown(null)).toBe(false)
    expect(checklistShown({ items: [step] })).toBe(true)
    expect(
      checklistShown({
        items: [
          { label: 'x', status: 'completed' },
          { label: 'y', status: 'in_progress' },
        ],
      }),
    ).toBe(true)
    expect(
      checklistShown({ items: [{ label: 'x', status: 'completed' }] }),
    ).toBe(false)
  })
})

describe('checklistTitle', () => {
  it('joins the group names in first-appearance order', () => {
    expect(
      checklistTitle({
        items: [
          { label: 'loose', status: 'completed' },
          { label: 'b1', status: 'completed', group: 'Rework' },
          { label: 't1', status: 'completed', group: 'Verify' },
          { label: 'b2', status: 'completed', group: 'Rework' },
        ],
      }),
    ).toBe('Rework · Verify')
  })
  it('names a list without groups by its first step', () => {
    expect(
      checklistTitle({
        items: [
          { label: 'Reproduce the flaky test', status: 'completed' },
          { label: 'Fix it', status: 'completed' },
        ],
      }),
    ).toBe('Reproduce the flaky test')
  })
})

describe('withChecklistMarkers', () => {
  it('returns the same array without a todo call', () => {
    const messages = [user('u'), reply('r')]
    expect(withChecklistMarkers(messages)).toBe(messages)
  })

  it('replaces each segment’s todo calls with one notice at the first', () => {
    const out = withChecklistMarkers([
      user('u1'),
      todo('t1', [step, step, step, step], { createdAt: 11 }),
      reply('r1'),
      todo('t2', [step]),
      user('u2'),
      todo('t3', [step]),
      user('u3'),
      todo('t4', []),
    ])
    expect(out.map((m) => m.id)).toEqual([
      'u1',
      't1:checklist',
      'r1',
      'u2',
      't3:checklist',
      'u3',
      't4:checklist',
    ])
    expect(out[1]).toEqual({
      id: 't1:checklist',
      role: 'system',
      kind: 'notice',
      tone: 'info',
      content: 'Checklist started · 1 step',
      createdAt: 11,
    })
    expect(out[4]).toMatchObject({ content: 'Checklist updated · 1 step' })
    expect(out[6]).toMatchObject({ content: 'Checklist cleared' })
  })

  it('says completed when the last call finished every step', () => {
    const done = { label: 'A', status: 'completed' } as const
    const out = withChecklistMarkers([
      user('u1'),
      todo('t1', [step, step]),
      todo('t2', [done, done]),
      user('u2'),
      todo('t3', [done]),
      user('u3'),
      todo('t4', [done, step]),
    ])
    expect(out[1]).toMatchObject({ content: 'Checklist completed · 2 steps' })
    expect(out[3]).toMatchObject({ content: 'Checklist completed · 1 step' })
    expect(out[5]).toMatchObject({ content: 'Checklist updated · 2 steps' })
  })

  it('keeps the plain text when only unloaded calls carry no items', () => {
    const out = withChecklistMarkers([
      todo('t1', undefined, { unloaded: true }),
      todo('t2', undefined, { unloaded: true }),
    ])
    expect(out[0]).toMatchObject({ content: 'Checklist started' })
  })

  it('marks a todo call that is still running', () => {
    const out = withChecklistMarkers([
      user('u'),
      todo('t1', [step, step], { running: true }),
    ])
    expect(out[1]).toMatchObject({
      id: 't1:checklist',
      content: 'Checklist started · 2 steps',
    })
  })

  it('counts steps from the last loaded call', () => {
    const out = withChecklistMarkers([
      todo('t1', [step, step]),
      todo('t2', undefined, { unloaded: true }),
    ])
    expect(out).toHaveLength(1)
    expect(out[0]).toMatchObject({ content: 'Checklist started · 2 steps' })
    expect(withChecklistMarkers([todo('t1', undefined)])[0]).toMatchObject({
      content: 'Checklist started',
    })
  })

  it('ignores failed calls and drops a segment that only failed', () => {
    const failed = { output: { error: { message: 'bad' } } }
    expect(withChecklistMarkers([user('u'), todo('t1', [], failed)])).toEqual([
      user('u'),
    ])
    const out = withChecklistMarkers([
      todo('t1', [step, step]),
      todo('t2', [], failed),
    ])
    expect(out).toHaveLength(1)
    expect(out[0]).toMatchObject({ content: 'Checklist started · 2 steps' })
  })

  it('knows an unloaded call failed from the flag its result kept', () => {
    const lost = { unloaded: true, failed: true }
    expect(
      withChecklistMarkers([user('u'), todo('t1', undefined, lost)]),
    ).toEqual([user('u')])
  })

  it('never says completed from a call that failed', () => {
    const done = { label: 'A', status: 'completed' } as const
    for (const failed of [
      { output: { error: { message: 'bad' } } },
      { unloaded: true, failed: true },
    ]) {
      const out = withChecklistMarkers([
        todo('t1', [step, step]),
        todo('t2', [done, done], failed),
      ])
      expect(out).toHaveLength(1)
      expect(out[0]).toMatchObject({ content: 'Checklist started · 2 steps' })
    }
  })

  it('says started again when every earlier call failed', () => {
    const failed = { output: { error: { message: 'bad' } } }
    const out = withChecklistMarkers([
      todo('t1', [step], failed),
      user('u'),
      todo('t2', [step]),
    ])
    expect(out.map((m) => m.id)).toEqual(['u', 't2:checklist'])
    expect(out[1]).toMatchObject({ content: 'Checklist started · 1 step' })
  })
})
