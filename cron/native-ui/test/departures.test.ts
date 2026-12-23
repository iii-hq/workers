/** The departures board (C1): what it lists, what it folds, and the failures that wait to be opened. */
import { describe, expect, it } from 'vitest'
import { readListing } from '../src/model/api'
import { boardWindow, departures, failures } from '../src/model/departures'
import { countIn, firstIn, isSpent, nextOf, togetherIn, withHeard, withMark, withRun } from '../src/model/fires'
import { huesOf } from '../src/model/hues'
import { HOUR, midnight } from '../src/model/time'
import { stateOf } from '../src/model/words'
import { ALL, at, clockOf, listing, NOW, rows, windowOf } from './data'

const board = (ids: readonly string[] = ALL, now = NOW, max?: number) => {
  const l = listing(ids, now)
  const w = boardWindow(l.clock, now)
  return departures(l, windowOf(w.from, w.to, max, ids), huesOf(l.schedules).hues, now)
}
const lines = (d: ReturnType<typeof board>, key: string) =>
  d.sections
    .find((s) => s.key === key)
    ?.rows.map((r) => `${r.at === null ? '--:--' : hhmm(r.at)} ${r.title} | ${r.detail}${r.together ? ' !' : ''}`)
const hhmm = (t: number) => new Date(t - 3 * HOUR).toISOString().slice(11, 16)

describe('departures', () => {
  it('the approved board: next, live, later today, tomorrow', () => {
    const d = board()
    expect(d.next).toMatchObject({ at: at(0, 14, 30), from: at(0, 14, 15), others: [] })
    expect(d.next?.schedule.id).toBe('inventory')
    expect(d.live.map((s) => s.id)).toEqual(['poll'])
    expect(d.sections.map((s) => [s.title, s.more])).toEqual([
      ['LATER TODAY', '37 more runs of Sync inventory'],
      ['TOMORROW, SAT 19', '95 more runs of Sync inventory'],
      ['LATER', null],
    ])
    expect(lines(d, 'today')).toEqual([
      '15:00 Back up Postgres | Every 6 hours · backup::run',
      '16:00 Release freeze reminder | Once · notifies the chat Release 2.4',
      '17:30 billing::run | Weekdays · billing worker',
      '21:00 harness::sweep-pending | Together with Back up Postgres !',
    ])
    expect(lines(d, 'tomorrow')).toEqual([
      '00:00 Sync inventory | Every 15 minutes · inventory::run',
      '03:00 Nightly cleanup | Together with Back up Postgres !',
      '09:00 Back up Postgres | Every 6 hours · backup::run',
      '15:00 Back up Postgres | Every 6 hours · backup::run',
      '21:00 harness::sweep-pending | Together with Back up Postgres !',
    ])
    // What does not run today or tomorrow is still one tap away.
    expect(lines(d, 'later')).toEqual([
      '08:00 certs::check | Mon 21 · Mondays · certs worker',
      '09:00 Summarise open PRs | Mon 21 · Weekdays · runs an agent',
    ])
  })

  it('a row that stands for two opens either', () => {
    const row = board().sections[0].rows.find((r) => r.together)
    expect(row?.ids).toEqual(['sweep', 'backup'])
  })

  it('the next run goes on by itself when the clock passes it, with no new answer', () => {
    const l = listing()
    const w = boardWindow(l.clock, NOW)
    const window = windowOf(w.from, w.to)
    const later = at(0, 14, 59, 59)
    const d = departures(l, window, huesOf(l.schedules).hues, later)
    // 15:00: two start, and the backup is the rarer.
    expect(d.next?.at).toBe(at(0, 15))
    expect(d.next?.schedule.id).toBe('backup')
    expect(d.next?.others.map((s) => s.id)).toEqual(['inventory'])
    expect(d.sections[0].more).toBe('35 more runs of Sync inventory')
    expect(d.sections[0].rows[0].title).toBe('Release freeze reminder')
  })

  it('counts the same from a band as fire by fire', () => {
    const l = listing()
    const w = boardWindow(l.clock, NOW)
    const exact = windowOf(w.from, w.to, 2000)
    const bands = windowOf(w.from, w.to, 50)
    expect(bands.fires.get('inventory')?.band).not.toBeNull()
    for (const [from, to] of [
      [NOW, at(1)],
      [at(1), at(2)],
      [at(0, 15), at(0, 15) + 1],
      [w.from, w.to],
    ]) {
      expect(countIn(bands.fires.get('inventory'), from, to)).toBe(countIn(exact.fires.get('inventory'), from, to))
      expect(firstIn(bands.fires.get('inventory'), from, to)).toBe(firstIn(exact.fires.get('inventory'), from, to))
    }
    expect(board(ALL, NOW, 50).sections.map((s) => s.more)).toEqual(board().sections.map((s) => s.more))
  })

  it('late at night a frequent schedule has its last runs as rows, and the day turns', () => {
    const d = board(['inventory', 'cleanup'], at(0, 23, 20))
    expect(d.next?.at).toBe(at(0, 23, 30))
    expect(lines(d, 'today')).toEqual(['23:45 Sync inventory | Every 15 minutes · inventory::run'])
    const after = board(['inventory', 'cleanup'], at(1, 0, 5))
    expect(after.sections.map((s) => s.title)).toEqual(['LATER TODAY', 'TOMORROW, SUN 20'])
  })

  it('what does not run says why, and nothing else is invented', () => {
    const raw = rows(['backup', 'certs', 'freeze'])
    raw[0].enabled = false
    raw[0].next_at = undefined
    raw[1].enabled = false
    raw[1].next_at = undefined
    raw[2].next_at = undefined
    const l = readListing({ store: 'ready', clock: clockOf(), schedules: raw })
    const w = boardWindow(l.clock, NOW)
    const d = departures(l, windowOf(w.from, w.to, 400, []), huesOf(l.schedules).hues, NOW)
    expect(d.next).toBeNull()
    expect(d.sections.map((s) => s.title)).toEqual(['NOT RUNNING'])
    expect(lines(d, 'idle')).toEqual([
      '--:-- Back up Postgres | Paused · Every 6 hours · backup::run',
      '--:-- certs::check | Its worker is away · Mondays · certs worker',
      '--:-- Release freeze reminder | Ended: nothing left to run · Once · notifies the chat Release 2.4',
    ])
    const empty = departures(listing([]), windowOf(w.from, w.to, 400, []), new Map(), NOW)
    expect(empty).toEqual({ next: null, skipped: [], live: [], sections: [] })
  })

  it('a filter keeps the rows that match', () => {
    const l = listing()
    const w = boardWindow(l.clock, NOW)
    const d = departures(l, windowOf(w.from, w.to), huesOf(l.schedules).hues, NOW, (s) => s.id === 'backup')
    expect(d.next?.schedule.id).toBe('backup')
    expect(d.live).toEqual([])
    expect(d.sections.flatMap((s) => s.rows).every((r) => r.title === 'Back up Postgres')).toBe(true)
  })
})

describe('the next fire', () => {
  it('is the worker’s until it passes; then arithmetic, the window, or a new answer', () => {
    const l = listing()
    const by = (id: string) => l.schedules.find((s) => s.id === id)!
    const w = windowOf(at(0), at(2))
    expect(nextOf(by('inventory'), w.fires.get('inventory'), at(0, 18, 1))).toBe(at(0, 18, 15))
    expect(nextOf(by('backup'), w.fires.get('backup'), at(0, 15))).toBe(at(0, 21))
    expect(nextOf(by('cleanup'), w.fires.get('cleanup'), at(1, 3))).toBeNull()
    expect(isSpent(by('cleanup'), w.fires.get('cleanup'), at(1, 3))).toBe(true)
    expect(isSpent(by('cleanup'), w.fires.get('cleanup'), NOW)).toBe(false)
    // One with an end stops at it.
    const ending = { ...by('inventory'), endsAt: at(0, 15) }
    expect(nextOf(ending, undefined, at(0, 14, 50))).toBeNull()
    expect(nextOf({ ...by('inventory'), enabled: false }, undefined, NOW)).toBeNull()
  })
})

describe('together', () => {
  it('is the same second, and not for what fires every hour or more often', () => {
    const l = listing()
    const w = windowOf(at(0), at(1))
    const groups = togetherIn(l.schedules, w.fires, at(0), at(1))
    expect(groups.map((g) => [hhmm(g.at), g.schedules.map((s) => s.id)])).toEqual([
      ['03:00', ['cleanup', 'backup']],
      ['09:00', ['digest', 'backup']],
      ['21:00', ['sweep', 'backup']],
    ])
  })

  it('a second apart is not together', () => {
    const l = listing(['backup', 'cleanup'])
    const w = windowOf(at(0), at(1), 400, ['backup', 'cleanup'])
    const fires = new Map(w.fires)
    fires.set('cleanup', { id: 'cleanup', at: [at(0, 3) + 1000], band: null, marks: [] })
    expect(togetherIn(l.schedules, fires, at(0), at(1))).toEqual([])
  })
})

describe('failures', () => {
  const mark = (t: number, status = 'failed', id = `r${t}`) => ({ id, at: t, status })
  const l = listing()
  const w = boardWindow(l.clock, NOW)
  const window = windowOf(w.from, w.to, 400, ALL, {
    inventory: [mark(at(0, 11, 30)), mark(at(0, 11, 45), 'skipped')],
    backup: [mark(at(-1, 15), 'blocked'), mark(at(0, 9), 'interrupted')],
    cleanup: [mark(at(0, 3), 'missed')],
  })

  it('stay until opened, whatever passed later; skipped and missed are not failures', () => {
    const all = failures(l, window, {}, NOW)
    expect(all.map((f) => [f.schedule.id, f.at, f.times])).toEqual([
      ['inventory', at(0, 11, 30), 1],
      ['backup', at(0, 9), 2],
    ])
    expect(
      failures(l, window, { inventory: at(0, 11, 30), backup: at(-1, 15) }, NOW).map((f) => [f.schedule.id, f.times]),
    ).toEqual([['backup', 1]])
  })

  it('an older one still shows while it is the last run', () => {
    const raw = rows(['digest'])
    raw[0].last = { id: 'old', status: 'failed', scheduled_at: at(-2, 9), started_at: at(-2, 9), error: 'x' }
    const old = readListing({ store: 'ready', clock: clockOf(), schedules: raw })
    expect(failures(old, windowOf(w.from, w.to, 400, []), {}, NOW)).toMatchObject([{ at: at(-2, 9), runId: 'old' }])
    expect(failures(old, windowOf(w.from, w.to, 400, []), { digest: at(-2, 9) }, NOW)).toEqual([])
  })
})

it('a limit of runs that is used up leaves no next one', () => {
  const next = (fired: number, now: number) => {
    const [row] = rows(['inventory'])
    const l = readListing({ store: 'ready', clock: clockOf(), schedules: [{ ...row, max_fires: 50, fired }] })
    return nextOf(l.schedules[0], undefined, now)
  }
  expect(next(49, at(0, 14, 31))).toBe(at(0, 14, 45))
  // The last of them ran at 14:30.
  expect(next(50, at(0, 14, 31))).toBeNull()
})

it('while its last run goes on it is running, and ended after that', () => {
  const said = (running_ids: string[]) => {
    const [row] = rows(['cleanup'])
    const over = { ...row, next_at: undefined, running: running_ids.length, running_ids }
    return stateOf(readListing({ store: 'ready', clock: clockOf(), schedules: [over] }).schedules[0])
  }
  expect([said(['a']), said([])]).toEqual(['Running', 'Ended'])
})

describe('a run as it happens', () => {
  const run = (status: string, more = {}) => ({
    id: 'a'.repeat(32),
    status: status as 'ok',
    scheduledAt: at(0, 14, 15),
    startedAt: at(0, 14, 15),
    tookMs: 1200,
    error: null,
    sessionId: null,
    brief: false,
    late: false,
    count: 1,
    until: null,
    onRequest: false,
    skippedBy: null,
    ...more,
  })

  it('starts and ends on the listing', () => {
    const s = listing(['inventory']).schedules[0]
    const began = withRun(s, { scheduleId: 'inventory', run: run('running', { tookMs: null }) })
    expect([began.fires, began.saved?.running, began.saved?.last]).toEqual([49, ['a'.repeat(32)], null])
    const ended = withRun(began, { scheduleId: 'inventory', run: run('failed') })
    expect([ended.fires, ended.failed, ended.saved?.running, ended.saved?.last?.status]).toEqual([49, 2, [], 'failed'])
    const missed = withRun(ended, {
      scheduleId: 'inventory',
      run: run('missed', { id: 'b'.repeat(32), startedAt: null, count: 12 }),
    })
    expect([missed.fires, missed.failed, missed.saved?.running]).toEqual([49, 2, []])
    // How it goes is said by the last one that ran.
    expect(missed.saved?.last?.status).toBe('failed')
    expect(withRun(s, { scheduleId: 'other', run: run('ok') })).toBe(s)
  })

  it('is counted once, whether the listing that was read is from before it or after', () => {
    const l = listing(['inventory'])
    const event = (status: string, id: string, more = {}) => ({
      scheduleId: 'inventory',
      run: run(status, { id: id.repeat(32), ...more }),
    })
    const heard = [
      event('running', 'a'),
      event('ok', 'a'),
      event('skipped', 's', { startedAt: null }),
      event('running', 'b'),
      event('failed', 'b'),
      event('running', 'c'),
      // Queued: it starts before the end of the one before it is written.
      event('running', 'd'),
      event('ok', 'd'),
      event('running', 'e'),
    ]
    const told = (from: number) => {
      const read = {
        ...l,
        schedules: heard.slice(0, from).reduce((all, e) => all.map((s) => withRun(s, e)), l.schedules),
      }
      const [s] = withHeard(read, heard).schedules
      const running = s.saved?.running.map((id) => id[0]).join()
      return [s.fires, s.failed, s.saved?.fired, running, s.saved?.last?.id[0]]
    }
    const all = heard.map((_, from) => told(from))
    expect(all).toEqual(heard.map(() => told(heard.length)))
    expect(all[0]).toEqual([53, 2, 53, 'c,e', 'd'])
    // Nothing happened meanwhile: as it was read.
    expect(withHeard(l, [])).toBe(l)
  })

  it('that waited for the one before it starts, though that one has not ended here yet', () => {
    const [s] = listing(['inventory']).schedules
    const event = (status: string, id: string) => ({ scheduleId: 'inventory', run: run(status, { id: id.repeat(32) }) })
    const both = [event('running', 'a'), event('running', 'b')].reduce(withRun, s)
    expect([both.fires, both.saved?.fired]).toEqual([s.fires + 2, (s.saved?.fired ?? 0) + 2])
    const ended = withRun(both, event('ok', 'a'))
    expect(ended.saved?.running).toEqual(['b'.repeat(32)])
    expect(withRun(ended, event('ok', 'b')).saved?.running).toEqual([])
  })

  it('its mark changes state and goes when it passed', () => {
    const w = windowOf(midnight(listing([]).clock, NOW), at(1), 400, ['inventory'])
    const running = withMark(w, { scheduleId: 'inventory', run: run('running') })
    expect(running.fires.get('inventory')?.marks.map((m) => m.status)).toEqual(['running'])
    const failed = withMark(running, { scheduleId: 'inventory', run: run('failed') })
    expect(failed.fires.get('inventory')?.marks.map((m) => m.status)).toEqual(['failed'])
    expect(withMark(running, { scheduleId: 'inventory', run: run('ok') }).fires.get('inventory')?.marks).toEqual([])
    // Outside the window, or of a schedule it does not hold: the same window.
    expect(withMark(w, { scheduleId: 'inventory', run: run('failed', { scheduledAt: at(3) }) })).toBe(w)
    expect(withMark(w, { scheduleId: 'nobody', run: run('failed') })).toBe(w)
  })
})

it('the board reads from yesterday to the end of tomorrow, the same all day', () => {
  const { clock } = listing()
  expect(boardWindow(clock, NOW)).toEqual({ from: at(-1), to: at(2) })
  expect(boardWindow(clock, at(0))).toEqual(boardWindow(clock, at(0, 23, 59, 59)))
})
