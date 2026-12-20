/** The tracks (C6) and the week by hour (C7). */
import { describe, expect, it } from 'vitest'
import { readFires, readListing } from '../src/model/api'
import { huesOf } from '../src/model/hues'
import { HOUR, MINUTE } from '../src/model/time'
import { dialMarks, leftToday, togetherText, tracks, type Zoom, zoomWindow } from '../src/model/tracks'
import { cellOf, offAtFirst, quietStretch, week, weekWindow } from '../src/model/week'
import { ALL, at, clockOf, JOBS, listing, NOW, rows, SAO_PAULO, savedRow, windowOf } from './data'

const l = listing()
const hues = huesOf(l.schedules).hues

const show = (zoom: Zoom, marks = {}, max = 100) => {
  const w = zoomWindow(zoom, l.clock, NOW)
  return tracks(l, windowOf(w.from, w.to, max, ALL, marks), hues, zoom, NOW)
}

describe('tracks', () => {
  it('the zooms: three hours each way, the day, the week', () => {
    expect(zoomWindow(0, l.clock, NOW)).toEqual({ from: at(0, 11), to: at(0, 17) })
    expect(zoomWindow(1, l.clock, NOW)).toEqual({ from: at(0), to: at(1) })
    expect(zoomWindow(2, l.clock, NOW)).toEqual({ from: at(0), to: at(7) })
  })

  it('today: a lane each, the busiest first; a stripe for the one that never rests; a note where nothing is in view', () => {
    const t = show(1)
    expect(t.tracks.map((x) => [x.label, x.detail])).toEqual([
      ['payments::poll', 'Every 10 seconds'],
      ['Sync inventory', 'Every 15 minutes'],
      ['Back up Postgres', 'Every 6 hours'],
      ['Release freeze reminder', 'Once, today at 16:00'],
      ['billing::run', 'Weekdays at 17:30'],
      ['harness::sweep-pending', 'Every day at 21:00'],
      ['Nightly cleanup', 'Every day at 03:00'],
      ['certs::check', 'Mondays at 08:00'],
      ['Summarise open PRs', 'Weekdays at 09:00'],
    ])
    const by = new Map(t.tracks.map((x) => [x.id, x]))
    expect(by.get('poll')).toMatchObject({ band: { every: 10_000, from: at(0) }, marks: [] })
    expect(by.get('inventory')?.marks).toHaveLength(96)
    expect(by.get('backup')?.marks.map((m) => m.at)).toEqual([3, 9, 15, 21].map((h) => at(0, h)))
    expect(by.get('certs')).toMatchObject({ marks: [], note: 'Next Mon 08:00' })
  })

  it('a failed run is marked, a blocked one too, and a missed one is hollow', () => {
    const t = show(1, {
      inventory: [{ id: 'bad', at: at(0, 11, 30), status: 'failed' }],
      backup: [
        { id: 'no', at: at(0, 3), status: 'blocked' },
        { id: 'off', at: at(0, 9), status: 'missed', count: 2 },
      ],
      poll: [{ id: 'p', at: at(0, 10), status: 'interrupted' }],
    })
    const by = new Map(t.tracks.map((x) => [x.id, x]))
    expect(by.get('inventory')?.marks.filter((m) => m.state)).toEqual([
      { id: 'bad', at: at(0, 11, 30), state: 'failed' },
    ])
    expect(by.get('inventory')?.marks).toHaveLength(96)
    expect(by.get('backup')?.marks.map((m) => m.state)).toEqual(['failed', 'missed', undefined, undefined])
    expect(by.get('poll')?.marks).toEqual([{ id: 'p', at: at(0, 10), state: 'failed' }])
  })

  it('an empty lane says why: paused, or that it can’t run', () => {
    const [cleanup, digest] = rows(['cleanup', 'digest'])
    const off = { enabled: false, next_at: undefined }
    const both = readListing({
      clock: clockOf(),
      schedules: [
        { ...cleanup, ...off },
        { ...digest, ...off, broken: 'unknown field `format`' },
      ],
    })
    const w = zoomWindow(1, both.clock, NOW)
    const { tracks: lanes } = tracks(both, windowOf(w.from, w.to, 100, []), hues, 1, NOW)
    expect(lanes.map((x) => x.note).sort()).toEqual(['Can’t run', 'Paused'])
  })

  it('what starts together is lit down the lanes and said in a sentence', () => {
    const t = show(1)
    expect(t.highlights.map((h) => [h.at, h.label])).toEqual([
      [at(0, 3), 'Nightly cleanup and Back up Postgres start together'],
      [at(0, 9), 'Summarise open PRs and Back up Postgres start together'],
      [at(0, 21), 'harness::sweep-pending and Back up Postgres start together'],
    ])
    expect(t.together).toBe('03:00, 09:00 and 21:00 each start two jobs')
    // Over a week the same times come back each day: they are said once, and lit only on the starts chart,
    // since three a day would tint most of the lanes.
    const week = show(2)
    expect(week.together).toBe('03:00, 09:00 and 21:00 each start two jobs')
    expect(week.highlights).toEqual([])
    expect(week.load.tones.filter((t) => t === 'warning').length).toBeGreaterThanOrEqual(7)
    expect(show(0).together).toBeNull()
  })

  it('the sentence, for one time, for many, and for uneven ones', () => {
    const g = (h: number, n: number) => ({ at: at(0, h), schedules: Array(n).fill(0) })
    expect(togetherText([g(3, 2)], l.clock)).toBe('03:00 starts two jobs')
    expect(togetherText([g(3, 12)], l.clock)).toBe('03:00 starts 12 jobs')
    expect(togetherText([g(3, 2), g(9, 3)], l.clock)).toBe('03:00 and 09:00 each start two or more jobs')
    expect(
      togetherText(
        [1, 2, 3, 4, 5, 6].map((h) => g(h, 2)),
        l.clock,
      ),
    ).toBe('01:00, 02:00, 03:00, 04:00 and 2 more times each start two jobs')
    expect(togetherText([], l.clock)).toBeNull()
  })

  it('the load strip: starts per half hour, without the one that fires all the time', () => {
    const { load } = show(1)
    expect([load.title, load.without]).toEqual(['Starts per half hour', 'Without payments::poll'])
    expect(load.counts).toHaveLength(48)
    // 00:00: two syncs. 03:00: two syncs, the backup and the cleanup.
    expect([load.counts[0], load.counts[6], load.counts[42]]).toEqual([2, 4, 4])
    expect(load.tones.map((t, i) => (t === 'warning' ? i : -1)).filter((i) => i >= 0)).toEqual([6, 18, 42])
    expect([load.labels[0], load.labels[29]]).toEqual(['00:00', '14:30'])
    expect(show(0).load.counts).toHaveLength(36)
    expect(show(2).load.counts).toHaveLength(56)
    expect(show(2).load.labels[8]).toBe('Sat 00:00')
  })

  it('past the marks the host draws, the busiest lanes become stripes', () => {
    const many = Array.from({ length: 30 }, (_, i) => ({ ...rows(['inventory'])[0], id: `s${i}`, name: `S${i}` }))
    const big = readListing({ store: 'ready', clock: clockOf(), schedules: [...many, ...rows(['backup'])] })
    const w = zoomWindow(1, big.clock, NOW)
    const fires = windowOf(w.from, w.to, 100, ['inventory']).fires.get('inventory')!
    const answer = {
      clock: clockOf(),
      schedules: [
        ...many.map((s) => ({ id: s.id, fires: fires.at })),
        { id: 'backup', fires: [at(0, 3), at(0, 9), at(0, 15), at(0, 21)] },
      ],
    }
    const t = tracks(big, readFires(answer, w.from, w.to), new Map(), 1, NOW)
    const total = t.tracks.reduce((n, x) => n + x.marks.length, 0)
    expect(total).toBeLessThanOrEqual(2000)
    expect(t.tracks[0].band).toMatchObject({ every: 15 * MINUTE, from: at(0) })
    expect(t.tracks.find((x) => x.id === 'backup')?.marks).toHaveLength(4)
  })

  it('a stripe is drawn over the stretch it runs in now, or the next one, never over the gap between', () => {
    const w = zoomWindow(1, l.clock, NOW)
    const band = (spans: [number, number][]) => ({
      clock: clockOf(),
      schedules: [
        ...ALL.filter((id) => id !== 'poll').map((id) => ({ id, fires: [] })),
        { id: 'poll', band: { every_ms: 10_000, count: 1, spans: spans.map(([from, to]) => ({ from, to })) } },
      ],
    })
    const lane = (spans: [number, number][]) =>
      tracks(l, readFires(band(spans), w.from, w.to), hues, 1, NOW).tracks.find((x) => x.id === 'poll')?.band
    expect(
      lane([
        [at(0, 9), at(0, 12)],
        [at(0, 13), at(0, 17)],
        [at(0, 19), at(0, 20)],
      ]),
    ).toEqual({ every: 10_000, from: at(0, 13), to: at(0, 17) })
    expect(
      lane([
        [at(0, 9), at(0, 12)],
        [at(0, 19), at(0, 20)],
      ]),
    ).toEqual({ every: 10_000, from: at(0, 19), to: at(0, 20) })
    expect(lane([[at(0, 9), at(0, 12)]])).toEqual({ every: 10_000, from: at(0, 9), to: at(0, 12) })
  })

  it('more runs today than the dial has marks for: each time still shows, the close ones as one', () => {
    const many = Array.from({ length: 30 }, (_, i) => ({ ...rows(['backup'])[0], id: `s${i}`, name: `S${i}` }))
    const big = readListing({ store: 'ready', clock: clockOf(), schedules: many })
    const w = zoomWindow(1, big.clock, NOW)
    const answer = {
      clock: clockOf(),
      schedules: many.map((s, i) => ({ id: s.id, fires: [3, 9, 15, 21].map((h) => at(0, h, i)) })),
    }
    const marks = dialMarks(big, readFires(answer, w.from, w.to), new Map(), NOW)
    expect(marks.length).toBeLessThanOrEqual(96)
    expect(marks.at(-1)?.minute).toBeGreaterThanOrEqual(21 * 60)
    expect(new Set(marks.map((m) => Math.floor(m.minute / 60)))).toEqual(new Set([3, 9, 15, 21]))
    const late = marks.filter((m) => m.minute >= 21 * 60)
    expect(late.map((m) => m.label).join(' ')).toContain('21:29')
    const runs = marks.reduce((n, m) => n + Number(/, (\d+) runs (from|at)/.exec(m.label ?? '')?.[1] ?? 1), 0)
    expect(runs).toBe(120)
  })

  it('runs that went the same way one after another are one mark, as long as they took', () => {
    const w = zoomWindow(1, l.clock, NOW)
    const span = { id: 'f'.repeat(32), at: at(0, 10), status: 'failed', count: 40, until: at(0, 10, 6, 30) }
    const t = tracks(l, windowOf(w.from, w.to, 100, ALL, { poll: [span] }), hues, 1, NOW)
    const marks = t.tracks.find((x) => x.id === 'poll')?.marks ?? []
    expect(marks).toEqual([{ id: span.id, at: at(0, 10), for: span.until - span.at, state: 'failed' }])
  })

  it('what is left of today, for the widget', () => {
    const w = zoomWindow(1, l.clock, NOW)
    expect(leftToday(l, windowOf(w.from, w.to), NOW)).toEqual({ left: 38 + 5, failed: 0 })
  })
})

describe('a free time of the hour', () => {
  it('is one nothing starts at, also when one schedule starts twice in it', () => {
    JOBS.twice = {
      row: savedRow('twice', 'Twice', '0 0,15 9 * * *', 2, {
        kind: 'daily',
        times: ['09:00', '09:15'],
        timezone: SAO_PAULO,
      }),
      hours: [9, 9.25],
    }
    try {
      const l = listing(['twice'])
      const w = weekWindow(l.clock, NOW)
      const fires = windowOf(w.from, w.to, 200, ['twice'])
      const v = week(l, fires, new Map(), new Set(), NOW)
      expect(cellOf(v, fires, l, new Map(), 33, NOW).time).toBe('09:30')
    } finally {
      delete JOBS.twice
    }
  })
})

describe('the week by hour', () => {
  const w = weekWindow(l.clock, NOW)
  const window = windowOf(w.from, w.to, 200)
  const off = new Set([...offAtFirst(l.schedules), 'freeze'])
  const grid = week(l, window, hues, off, NOW)
  const cell = (r: number, c: number) => grid.cells.find((x) => x.r === r && x.c === c)

  it('starts without the ones that fire every hour or more often', () => {
    expect(offAtFirst(l.schedules)).toEqual(['poll', 'inventory'])
  })

  it('the approved grid: days, dots, what starts together, the hours gone by', () => {
    expect(grid.rows).toEqual(['Today', 'Sat', 'Sun', 'Mon', 'Tue', 'Wed', 'Thu'])
    expect(grid.details.slice(0, 2)).toEqual(['18 Dec', '19 Dec'])
    expect(cell(3, 9)).toEqual({
      r: 3,
      c: 9,
      dots: [hues.get('digest'), hues.get('backup')],
      tone: 'warning',
      label: 'Monday 09:00, Summarise open PRs and Back up Postgres',
    })
    expect(cell(3, 8)?.dots).toEqual([hues.get('certs')])
    expect(cell(0, 3)).toMatchObject({ dim: true, tone: 'warning' })
    expect(cell(0, 14)).toBeUndefined()
    expect(cell(1, 9)?.dots).toEqual([hues.get('backup')])
  })

  it('the longest quiet stretch, across midnight', () => {
    expect(grid.quietText).toBe('Longest quiet stretch, 5 h from today 22:00')
    expect([cell(0, 22), cell(0, 23), cell(1, 0), cell(1, 2)].map((c) => c?.tone)).toEqual(Array(4).fill('success'))
    expect(cell(1, 3)?.tone).toBe('warning')
  })

  it('with everything on, nothing is quiet', () => {
    const all = week(l, window, hues, new Set(), NOW)
    expect(all.quietText).toBe('No quiet stretch with these schedules')
    // A stripe fills each of its hours, with its runs.
    expect(all.hours[30].find((x) => x.schedule.id === 'inventory')).toMatchObject({ at: at(1, 6), runs: 4 })
    const none = week(listing([]), windowOf(w.from, w.to, 200, []), hues, new Set(), NOW)
    expect(none.quietText).toBe('Nothing starts in these seven days')
    const often = listing(['poll', 'inventory'])
    const turnedOff = week(
      often,
      windowOf(w.from, w.to, 200, ['poll', 'inventory']),
      hues,
      new Set(['poll', 'inventory']),
      NOW,
    )
    expect(turnedOff.quietText).toBe('Only the 2 turned off start in these seven days')
    const one = week(often, windowOf(w.from, w.to, 200, ['poll', 'inventory']), hues, new Set(['poll']), NOW)
    expect(one.quietText).not.toMatch(/^Nothing|^Only/)
  })

  it('never counts the hours gone by', () => {
    const busy = Array.from({ length: 168 }, (_, h) => h >= 20 && h % 4 === 0)
    expect(quietStretch(busy, 14)).toEqual({ from: 14, hours: 6 })
    expect(quietStretch(busy, 19)).toEqual({ from: 21, hours: 3 })
    expect(quietStretch(Array(168).fill(true), 0)).toBeNull()
  })

  it('an hour: its runs, and what it is for a new schedule', () => {
    const c = cellOf(grid, window, l, hues, 3 * 24 + 9, NOW)
    expect([c.title, c.subtitle]).toEqual(['Monday 21, 09:00', '2 runs in this hour'])
    expect(c.rows.map((r) => [r.title, r.detail])).toEqual([
      ['Summarise open PRs', 'Weekdays, wakes an agent'],
      ['Back up Postgres', 'Every 6 hours, backup::run'],
    ])
    expect(c.together.map((s) => s.id)).toEqual(['digest', 'backup'])
    expect([c.weekday, c.time]).toEqual([0, '09:15'])
    const empty = cellOf(grid, window, l, hues, 22, NOW)
    expect([empty.title, empty.subtitle, empty.rows, empty.together]).toEqual([
      'Friday 18, 22:00',
      'Nothing runs in this hour',
      [],
      [],
    ])
  })

  it('a day with 23 hours keeps 24 cells and puts a fire in the hour the clock shows', () => {
    // New York jumps from 02:00 to 03:00 on 14 March 2027.
    const now = Date.UTC(2027, 2, 13, 17)
    const jump = Date.UTC(2027, 2, 14, 7)
    const clock = {
      timezone: 'America/New_York',
      now,
      offsets: [
        { from: now - 35 * 24 * HOUR, seconds: -18000 },
        { from: jump, seconds: -14400 },
      ],
    }
    const raw = { ...rows(['backup'])[0], id: 'x', timezone: 'America/New_York' }
    const ny = readListing({ store: 'ready', clock, schedules: [raw] })
    const range = weekWindow(ny.clock, now)
    expect(range.to - range.from).toBe((7 * 24 - 1) * HOUR)
    const fires = [Date.UTC(2027, 2, 14, 6), jump, Date.UTC(2027, 2, 15, 7)]
    const g = week(
      ny,
      readFires({ clock, schedules: [{ id: 'x', fires }] }, range.from, range.to),
      new Map(),
      new Set(),
      now,
    )
    expect(g.cells.filter((x) => x.dots).map((x) => [x.r, x.c])).toEqual([
      [1, 1],
      [1, 3],
      [2, 3],
    ])
  })
})
