import { afterEach, describe, expect, it, vi } from 'vitest'
import { changeGoal, describeGoal, goalOf, goalWord, presentGoal } from './goal'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
afterEach(() => call.mockReset())

const MINUTE = 60_000
const stored = (over: Record<string, unknown> = {}) => ({
  goal: {
    id: 'goal_1a',
    session_id: 's-1',
    objective: 'All tests pass',
    status: 'active',
    turn: 4,
    max_turns: 25,
    started_at: 1_800_000_000_000,
    checks: 3,
    cost_usd: 0.004,
    last_check: { met: false, reason: 'Two tests fail.', at: 1 },
    ...over,
  },
})
const START = 1_800_000_000_000
const goal = (over?: Record<string, unknown>) => {
  const read = goalOf(stored(over), 's-1')
  if (!read) throw new Error('no goal')
  return read
}

describe('goalOf', () => {
  it('reads the goal of this chat', () => {
    expect(goal()).toMatchObject({
      objective: 'All tests pass',
      turn: 4,
      maxTurns: 25,
      found: 'Two tests fail.',
    })
  })
  it('has none for a fork, an unknown state or no goal at all', () => {
    expect(goalOf(stored(), 'the-fork')).toBeNull()
    expect(goalOf(stored({ status: 'ended' }), 's-1')).toBeNull()
    expect(goalOf(stored({ objective: ' ' }), 's-1')).toBeNull()
    expect(goalOf({ goal: 'x' }, 's-1')).toBeNull()
    expect(goalOf(undefined, 's-1')).toBeNull()
  })
})

describe('presentGoal', () => {
  it('counts the turns, the time, the checks and what they cost', () => {
    const now = START + 12 * MINUTE
    expect(presentGoal(goal(), true, now)).toEqual({
      title: 'Pursuing goal',
      facts: ['turn 4 of 25', '12m', '3 checks', 'under $0.01'],
      line: 'All tests pass',
    })
    const young = goal({ checks: 0, cost_usd: 0 })
    expect(presentGoal(young, false, START + 1)).toMatchObject({
      title: 'Goal set',
      facts: ['turn 4 of 25'],
    })
    expect(
      presentGoal(goal({ checks: 1, cost_usd: 0.237 }), true, START).facts,
    ).toEqual(['turn 4 of 25', '1 check', '$0.24'])
  })

  it('says why it is not running, in the words of the harness', () => {
    const told = (over: Record<string, unknown>) => {
      const { title, line } = presentGoal(goal(over), false, START + MINUTE)
      return [title, line]
    }
    expect(
      told({ status: 'waiting', why: 'question', message: 'Answer first.' }),
    ).toEqual(['Goal waits for you', 'Answer first.'])
    expect(
      told({ status: 'paused', why: 'turn_limit', message: '25 turns.' }),
    ).toEqual(['Goal paused', '25 turns.'])
    expect(
      told({ status: 'paused', why: 'usage_limit', message: 'Limit.' }),
    ).toEqual(['Goal hit a usage limit', 'Limit.'])
    // Never "Goal complete": only a model says so.
    expect(
      told({
        status: 'met',
        message: 'The model says the goal is met: 41 passed.',
        last_check: { met: true, reason: '41 passed' },
      }),
    ).toEqual(['The model says the goal is met', '41 passed'])
  })
})

it('says it in one sentence', () => {
  expect(describeGoal(null, false, START)).toContain('Write /goal')
  expect(describeGoal(goal({ checks: 0, cost_usd: 0 }), true, START)).toBe(
    'Pursuing goal, turn 4 of 25: All tests pass',
  )
  const paused = goal({ status: 'paused', message: 'You paused it.' })
  expect(describeGoal(paused, false, START)).toMatch(/pass — You paused it\.$/)
})

it('knows the words that change a goal from what to reach', () => {
  expect([' Pause ', 'RESUME', 'clear'].map(goalWord)).toEqual([
    'pause',
    'resume',
    'clear',
  ])
  expect(goalWord('clear the table')).toBeNull()
  expect(goalWord('')).toBeNull()
})

describe('changeGoal', () => {
  it('sends the command as the person', async () => {
    call.mockResolvedValue(stored({ status: 'paused', message: 'You did.' }))
    const now = await changeGoal('s-1', 'pause')
    expect(now).toMatchObject({ status: 'paused', message: 'You did.' })
    expect(call).toHaveBeenCalledWith('harness::send', {
      session_id: 's-1',
      message: '/goal pause',
      idempotency_key: expect.any(String),
    })
  })
  it('rejects with the sentence of the harness alone', async () => {
    call.mockRejectedValue(
      new Error(
        'handler error: {"code":"goal_refused","message":"This chat has no goal.","reason":"no_goal"}',
      ),
    )
    await expect(changeGoal('s-1', 'clear')).rejects.toThrow(
      /^This chat has no goal\.$/,
    )
    call.mockRejectedValue(new Error('timed out'))
    await expect(changeGoal('s-1', 'clear')).rejects.toThrow(
      /^\/goal clear failed: .*timed out/,
    )
  })
  it('answers none once it is over', async () => {
    call.mockResolvedValue(stored({ status: 'ended' }))
    expect(await changeGoal('s-1', 'clear')).toBeNull()
  })
})
