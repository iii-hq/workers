import { describe, expect, it } from 'vitest'
import type { Conversation } from '@/types/chat'
import { nextStatusSince, withoutStatusSince } from './status-since'

const PARKED = 'waiting for pending calls'

describe('nextStatusSince', () => {
  const started = nextStatusSince(
    undefined,
    {
      status: 'working',
      previous_status: 'done',
      status_reason: 'preparing context',
    },
    100,
  )

  it('starts with the change, and a new phase keeps the start', () => {
    expect(started.since).toBe(100)
    expect(
      nextStatusSince(
        started,
        {
          status: 'working',
          previous_status: 'working',
          status_reason: PARKED,
        },
        250,
      ),
    ).toEqual({
      status: 'working',
      since: 100,
      reason: PARKED,
      reasonSince: 250,
    })
  })

  it('does not take a phase for the start it did not hear', () => {
    const phase = {
      status: 'working',
      previous_status: 'working',
      status_reason: PARKED,
    } as const
    const joined = nextStatusSince(undefined, phase, 250)
    expect(joined.since).toBeUndefined()
    // The same phase told twice began the first time.
    expect(nextStatusSince(joined, phase, 300).reasonSince).toBe(250)
  })

  it('starts over with the next turn', () => {
    const done = nextStatusSince(
      started,
      {
        status: 'done',
        previous_status: 'working',
      },
      400,
    )
    expect(done).toMatchObject({ status: 'done', since: 400 })
    expect(
      nextStatusSince(
        done,
        {
          status: 'working',
          previous_status: 'done',
        },
        900,
      ).since,
    ).toBe(900)
  })
})

it('has the start by the engine’s clock too, for what the engine dates', () => {
  const failed = nextStatusSince(
    undefined,
    { status: 'error', previous_status: 'working', timestamp: 70 },
    100,
  )
  expect(failed).toMatchObject({ since: 100, at: 70 })
  // The same status told again, after a rename: it began when it did.
  expect(
    nextStatusSince(
      failed,
      { status: 'error', previous_status: 'error', timestamp: 90 },
      200,
    ).at,
  ).toBe(70)
})

describe('withoutStatusSince', () => {
  const chat = (id: string, extra: Partial<Conversation> = {}) =>
    ({
      id,
      title: id,
      model: null,
      messages: [],
      createdAt: 1,
      updatedAt: 1,
      ...extra,
    }) satisfies Conversation

  it('forgets when a status began, and only that', () => {
    const plain = chat('plain')
    const running = chat('running', {
      status: 'working',
      statusSince: { status: 'working', since: 5, reasonSince: 5 },
    })
    const next = withoutStatusSince([plain, running])
    expect(next[0]).toBe(plain)
    expect(next[1].status).toBe('working')
    expect(next[1].statusSince).toBeUndefined()
  })

  it('returns the same list when there is nothing to forget', () => {
    const list = [chat('a')]
    expect(withoutStatusSince(list)).toBe(list)
  })
})
