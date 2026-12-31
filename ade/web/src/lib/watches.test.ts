// @vitest-environment jsdom

import { describe, expect, it } from 'vitest'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import { parseWatch, watchLine, watchTarget, watchThing } from './watches'

const observer = (
  extra: Partial<SessionObserverInfo> = {},
): SessionObserverInfo => ({
  id: 'o1',
  functionId: 'parcels::parcel::on-event',
  delivery: { kind: 'notify' },
  ...extra,
})

describe('which watch an observer belongs to', () => {
  it('reads the watch id from the args or from a filter that pins it', () => {
    const target = {
      key: 'parcels::parcel\0w1',
      prefix: 'parcels::parcel',
      watchId: 'w1',
    }
    expect(watchTarget(observer({ args: { watch_id: 'w1' } }))).toEqual(target)
    for (const rule of ['w1', { $eq: 'w1' }, { $in: ['w1'] }]) {
      expect(
        watchTarget(observer({ filters: { 'input.watch_id': rule } })),
      ).toEqual(target)
    }
    expect(
      watchTarget(observer({ filters: { 'output.watch_id': { $eq: 'w1' } } })),
    ).toEqual(target)
  })

  it('keeps the namespace the worker is hosted in', () => {
    expect(
      watchTarget(observer({ namespace: 'home', args: { watch_id: 'w1' } })),
    ).toMatchObject({ namespace: 'home', key: 'parcels::parcel\0w1' })
  })

  it('leaves every other observer alone', () => {
    const args = { watch_id: 'w1' }
    expect(watchTarget(observer())).toBeNull()
    expect(
      watchTarget(observer({ functionId: 'cron::on-tick', args })),
    ).toBeNull()
    // `<worker>::on-event` has no thing, so no `watch-status` beside it.
    expect(
      watchTarget(observer({ functionId: 'parcels::on-event', args })),
    ).toBeNull()
    expect(
      watchTarget(
        observer({ filters: { 'input.watch_id': { $in: ['a', 'b'] } } }),
      ),
    ).toBeNull()
  })
})

describe('what the watch follows', () => {
  it('names the thing from the fields the worker answers', () => {
    expect(watchThing({ watch_id: 'w', repo: 'acme/shop', number: 12 })).toBe(
      'acme/shop#12',
    )
    expect(watchThing({ title: '#orders', channel: 'C012' })).toBe('#orders')
    expect(watchThing({ url: 'https://www.example.com/prices/' })).toBe(
      'example.com/prices',
    )
    expect(watchThing({ title: 'P-77', repo: 'acme/shop', number: 12 })).toBe(
      'P-77',
    )
  })

  it('guesses no name when the worker gives none', () => {
    expect(watchThing({ watch_id: 'w', status: 'active' })).toBeNull()
    expect(
      watchThing({ owner: 'anna', session: 's_1', account_name: 'desk' }),
    ).toBeNull()
    expect(watchThing({ project: 'shop', number: 12 })).toBeNull()
  })
})

describe('the line a person reads', () => {
  const now = new Date(2026, 5, 10, 12).getTime() // a Wednesday
  const line = (answer: Record<string, unknown>) => {
    const watch = parseWatch({ watch_id: 'w', title: 'P-77', ...answer })
    return watch && watchLine(watch, now)
  }

  it('says what is being watched, how it stands and until when', () => {
    expect(
      line({
        status: 'active',
        snapshot: { state: 'out_for_delivery' },
        expires_at: new Date(2026, 5, 12, 9).toISOString(),
      }),
    ).toEqual({
      label: 'Watching P-77',
      detail: 'out for delivery · until Friday',
    })
  })

  it('concludes nothing from the checks of a snapshot', () => {
    const check = (conclusion: string) => ({
      name: 'test',
      sha: 'new',
      status: 'completed',
      conclusion,
    })
    expect(
      line({
        status: 'active',
        snapshot: {
          state: 'open',
          head_sha: 'new',
          // The same check, run again.
          ci: {
            'check_run:1': check('failure'),
            'check_run:2': check('success'),
          },
        },
      })?.detail,
    ).toBe('open')
  })

  it('says a problem of the worker beside the state, not in its place', () => {
    const trouble = {
      snapshot: { state: 'open' },
      health: { last_error: 'outbox publication failed' },
    }
    const detail = 'open · its worker reports a problem'
    expect(line({ status: 'active', ...trouble })?.detail).toBe(detail)
    // A watch that ran for days can answer this while its worker recovers.
    expect(line({ status: 'preparing', ...trouble })?.detail).toBe(detail)
    expect(
      line({ status: 'preparing', snapshot: { state: 'open' } })?.detail,
    ).toBe('starting')
  })

  it.each([
    ['done', 'completed', 'Ended: it is done'],
    ['expired', 'expired', 'Ended: its time ran out'],
    ['unwatched', 'stopped', 'Ended: it was turned off'],
    ['no_observer', 'stopped', 'Ended: this chat no longer observed it'],
    ['unreadable', 'stopped', 'Ended: it could not be read any more'],
    ['no_progress', 'stopped', 'Ended: many events led to nothing new'],
  ])('says why it ended: %s', (stopped_because, status, detail) => {
    expect(line({ status, stopped_because })).toEqual({
      label: 'Watched P-77',
      detail,
    })
  })

  it('names the end state of a thing that is done', () => {
    expect(
      line({
        status: 'completed',
        snapshot: { state: 'closed', merged: true },
      })?.detail,
    ).toBe('Ended: merged')
    expect(
      line({ status: 'cleanup_pending', snapshot: { merged: true } })?.detail,
    ).toBe('Ended: merged')
    expect(
      line({
        status: 'stopped',
        stopped_because: 'unwatched',
        snapshot: { merged: true },
      })?.detail,
    ).toBe('Ended: it was turned off')
  })

  it('shows a state of the worker’s own in its words', () => {
    expect(line({ status: 'cleanup_pending' })?.detail).toBe(
      'Ended: cleanup pending',
    )
  })

  it('is no watch without a status', () => {
    expect(parseWatch({ watch_id: 'w' })).toBeNull()
    expect(parseWatch(null)).toBeNull()
  })
})
