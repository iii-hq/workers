import { describe, expect, it } from 'vitest'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { watchedPullRequests } from './pull-request-events'
import { parseWatch, type WatchState, watchTarget } from './watches'

/** The chat's observer and what `watch-status` answers for its watch. */
function watched(
  observer: Partial<SessionObserverInfo> = {},
  answer: Record<string, unknown> = {},
  known: Partial<WatchState> = {},
) {
  const named: SessionObserverInfo = {
    id: 'o1',
    functionId: 'github::pr::on-event',
    args: { watch_id: 'w1' },
    delivery: { kind: 'notify' },
    ...observer,
  }
  const target = watchTarget(named)
  const state = parseWatch({
    watch_id: 'w1',
    repo: 'Acme/Shop',
    number: 12,
    status: 'active',
    snapshot: {},
    health: { held_events: 0, observed: true },
    ...answer,
  })
  const watches =
    target && state
      ? [{ ...target, state: { ...state, ...known }, observers: [named] }]
      : []
  return [...watchedPullRequests(watches)]
}

describe('whose event the console may observe', () => {
  it('takes a pull request the chat watches, where the watch is', () => {
    expect(watched({ namespace: 'shop' })).toEqual([
      ['acme/shop#12', { namespace: 'shop' }],
    ])
  })

  it('leaves one alone whose watch no observer of the chat names', () => {
    expect(watched({ args: { repo: 'acme/shop', number: 12 } })).toEqual([])
  })

  it('leaves one alone that is named only where the worker does not look', () => {
    const by = (field: string) => ({
      args: {},
      filters: { [field]: { $eq: 'w1' } },
    })
    expect(watched(by('input.watch_id'))).toHaveLength(1)
    expect(watched(by('output.watch_id'))).toEqual([])
  })

  it('leaves a worker alone that lets any observer keep a watch', () => {
    expect(watched({}, { health: { last_error: null } })).toEqual([])
    expect(watched({}, { health: undefined })).toEqual([])
  })

  it('leaves a watch alone that has ended or has not started', () => {
    for (const status of ['completed', 'expired', 'stopped', 'preparing'])
      expect(watched({}, { status })).toEqual([])
    expect(watched({}, { stopped_because: 'unwatched' })).toEqual([])
  })

  it('leaves a watch alone that was started without checks', () => {
    expect(watched({}, { events: ['comments', 'reviews', 'pr'] })).toEqual([])
    expect(watched({}, { events: [] })).toEqual([])
    expect(watched({}, { events: ['ci', 'pr'] })).toHaveLength(1)
    // A worker that doesn't say.
    expect(watched({}, { events: null })).toHaveLength(1)
  })

  it('leaves a watch alone whose last read failed', () => {
    expect(watched({}, {}, { silent: true })).toEqual([])
  })

  it('leaves the watches of other workers alone', () => {
    expect(watched({ functionId: 'gitlab::mr::on-event' })).toEqual([])
  })
})
