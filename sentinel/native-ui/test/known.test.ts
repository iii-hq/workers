/** What the app may say, and what it can't know: a phone with a wrong clock, a worker just started, off or silent, and lists that are cut. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { DAY, HOUR, MINUTE } from '../src/model/time'
import { big } from './big'
import { at, look, NOW, STATUS } from './data'
import { called, changed, read, type World, world } from './fake'
import { home, on, shown, WIDE } from './kit'

const status = (w: World, more: object, ingest: object = {}): World => {
  w.status = { ...STATUS, ...more, ingest: { ...(STATUS.ingest as object), ...ingest } }
  return w
}
/** Everything closed an hour ago, before the worker began to read again. */
const calm = (): World => {
  const w = world()
  for (const id of ['smtp', 'wh', 'stock', 'gave', 'reset'])
    Object.assign(w.groups[id].row, {
      status: 'resolved',
      resolved_at_ms: NOW - HOUR,
      resolved_version: '1.8.0',
      regressed_at_ms: undefined,
    })
  // The last error came before it was closed.
  w.groups.smtp.times = w.groups.smtp.times.filter((t) => t < NOW - HOUR)
  w.groups.smtp.row.last_seen_ms = w.groups.smtp.times.at(-1)
  return w
}
const text = (host: TestHost, target?: string) => read(host, target).join('\n')

describe('a phone whose clock is wrong', () => {
  for (const ahead of [HOUR, -HOUR, 26 * HOUR]) {
    const phone = { now: NOW - ahead }
    const h = ahead / HOUR
    it(`says the same as one that is right, ${h} h off`, async () => {
      for (const [page, params, options] of [
        ['root', {}, {}],
        ['root', {}, WIDE],
        ['problem', { id: 'grp_wh' }, {}],
        ['problem', { id: 'grp_smtp' }, {}],
        ['day', {}, {}],
        ['quiet', {}, {}],
        ['silence', { id: 'grp_reset' }, {}],
      ] as const) {
        const right = read(await on(page, params, world(), options))
        const wrong = await on(page, params, world({ ahead }), { ...options, ...phone })
        expect(read(wrong), page).toEqual(right)
      }
    })

    it(`counts from the same moment, ${h} h off`, async () => {
      const w = status(world({ ahead }), {})
      w.groups.smtp.row.status = 'investigating'
      w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW - 38_000, finished_ms: undefined }))
      const host = await on('problem', { id: 'grp_smtp' }, w, phone)
      // The host counts on its own clock: 38 s is 38 s on both.
      expect(host.clock - Number(host.prop('look-clock', 'at'))).toBe(38_000)
      const quiet = await on('root', {}, Object.assign(calm(), { ahead }), phone)
      expect(quiet.clock - Number(quiet.prop('elapsed', 'at'))).toBe(NOW - Number(calm().groups.smtp.row.last_seen_ms))
    })

    it(`asks for the days before the worker's own, ${h} h off`, async () => {
      const host = await on('root', {}, world({ ahead }), phone)
      const [closed] = called(host, 'sentinel::groups::list').filter((q) => q.since_ms)
      expect(closed.since_ms).toBe(NOW - 30 * DAY)
      expect(called(host, 'sentinel::groups::activity')[0]).not.toHaveProperty('from_ms')
    })
  }

  it('draws no line at a now that is not there', async () => {
    const off = await on('day', {}, world({ ahead: HOUR }), { now: NOW - HOUR })
    expect(off.prop('lanes', 'now')).toBeFalsy()
    const ahead = await on('silence', { id: 'grp_reset' }, world({ ahead: HOUR }), { now: NOW - HOUR })
    expect(ahead.prop('ahead', 'now')).toBeFalsy()
    const close = await on('day', {}, world({ ahead: 20_000 }), { now: NOW - 20_000 })
    expect(close.prop('lanes', 'now')).toBe(true)
  })
})

describe('one error a moment ago', () => {
  it('is not quiet yet, and is after ten minutes', async () => {
    const w = world()
    // Alone in its hour: the ones before it stopped at 11:30.
    w.groups.wh.times.push(NOW - 20_000)
    w.groups.wh.row.last_seen_ms = NOW - 20_000
    const host = await on('root', {}, w)
    expect(text(host, 'need:grp_wh')).toContain('the last one at 14:25')
    expect(text(host, 'need:grp_wh')).not.toContain('quiet since')
    await host.tick(10 * MINUTE)
    expect(text(host, 'need:grp_wh')).toContain('quiet since 14:25')
  })
})

describe('one that was closed and came back on the same day', () => {
  it('is not said to have come back as often as it failed today', async () => {
    const w = world()
    const before = await on('problem', { id: 'grp_wh' }, w)
    expect(text(before)).toContain('Came back today, 41 times')
    Object.assign(w.groups.wh.row, { resolved_at_ms: NOW - 200 * MINUTE })
    const host = await on('problem', { id: 'grp_wh' }, w)
    expect(text(host)).toContain('Came back today')
    expect(text(host)).not.toContain('Came back today,')
  })
})

describe('a worker that was just started', () => {
  const since = NOW - 5 * MINUTE
  const fresh = (w: World) => status(w, {}, { reading_since_ms: since })

  it('does not say that a problem went quiet', async () => {
    const host = await on('root', {}, fresh(world()))
    expect(text(host, 'need:grp_wh')).toContain('the last one at 11:30')
    expect(text(host, 'today')).not.toMatch(/quiet since|stopped at/)
    const page = await on('problem', { id: 'grp_wh' }, fresh(world()))
    expect(text(page)).toContain('The last one at 11:30.')
    expect(text(page)).not.toMatch(/quiet since|stopped by itself/i)
  })

  it('counts the quiet from when it began, and says what it does not know', async () => {
    const host = await on('root', {}, fresh(calm()))
    expect(host.prop('elapsed', 'at')).toBe(since)
    expect(read(host, 'quiet-for')).toEqual([
      'QUIET FOR',
      'since 14:21',
      'Nothing needs you',
      'The last error you hear of was “SMTP 421 too many connections” in mailer, at 13:19.',
      'It has been reading since 14:21. Errors before that may be missing.',
    ])
    expect(text(host, 'closed')).not.toMatch(/not one since|none came back/)
  })

  it('leaves the hours nobody read out of the bars, and says so', async () => {
    const w = fresh(world())
    const host = await on('root', {}, w)
    const bars = host.prop('hours', 'series') as (number | null)[]
    expect(bars).toContain(null)
    expect(bars).not.toContain(0)
    expect(text(host, 'last-day')).toContain('It has been reading since 14:21.')
    const known = await on('root')
    expect(known.prop('hours', 'series')).toContain(0)
    expect(known.prop('hours', 'series')).not.toContain(null)
    expect(shown(known, 'gap') && known.prop('gap', 'visible')).toBe(false)
  })

  it('says it under the bars of a problem too', async () => {
    const host = await on('problem', { id: 'grp_smtp' }, fresh(world()))
    expect(text(host, 'since')).toContain('It has been reading since 14:21.')
    expect(text(await on('problem', { id: 'grp_smtp' }))).not.toContain('It has been reading since')
  })

  it('does not call a day without errors one with none', async () => {
    const none = () => world({ groups: {}, causes: {}, looks: [], moves: {} })
    const host = await on('today', {}, fresh(none()))
    expect(read(host, 'last-day')).toContain('None known')
    expect(read(host, 'hour')).toContain('None known')
    const widget = await home('hours', 'M', {}, fresh(none()))
    expect(widget.prop('hours', 'badge')).toBe('None known')
    expect((await home('hours', 'M', {}, fresh(world()))).prop('hours', 'badge')).toBe('71 known')
    const day = await home('today', 'L', {}, fresh(none()))
    expect(read(day, 'widget-empty')).toEqual(['No error of today is known'])
    const known = await home('today', 'L', {}, none())
    expect(read(known, 'widget-empty')).toEqual(['No errors today'])
  })
})

describe('a worker that reads nothing', () => {
  const off = (w: World) => status(w, { enabled: false }, { reading_since_ms: undefined })

  it('is not one at peace', async () => {
    const host = await on('root', {}, off(calm()))
    expect(shown(host, 'elapsed')).toBe(false)
    expect(read(host, 'quiet-for')).toEqual([
      'It is not watching',
      'What fails now is not read. The last error it knows of was “SMTP 421 too many connections” in mailer, at 13:19.',
    ])
    for (const [id, size] of [
      ['need', 'S'],
      ['step', 'M'],
    ] as const) {
      const widget = await home(id, size, {}, off(calm()))
      expect(read(widget, 'widget-quiet')).toEqual(['What fails now is not read', 'Not watching'])
    }
  })

  it('does not say that one goes on, nor that it stopped', async () => {
    const host = await on('root', {}, off(world()))
    expect(text(host)).not.toMatch(/still going|quiet since|stopped at/i)
    expect(text(host, 'need:grp_smtp')).toContain('the last one at 14:22')
  })

  it('that does not say how it is, is not said to watch', async () => {
    const w = calm()
    w.broken['sentinel::status'] = new HostError('function_not_found', 'no such function')
    const host = await on('root', {}, w)
    expect(shown(host, 'watching')).toBe(false)
    expect(shown(host, 'elapsed')).toBe(false)
    expect(read(host, 'quiet-for')).toEqual([
      'Nothing needs you',
      'The last error it knows of was “SMTP 421 too many connections” in mailer, at 13:19.',
    ])
    const widget = await home('need', 'S', {}, w)
    expect(read(widget, 'widget-quiet')).toEqual(['Nothing needs you'])
  })

  it('that stops to answer leaves nothing quiet by itself', async () => {
    const w = world()
    const host = await on('root', {}, w)
    expect(text(host, 'need:grp_wh')).toContain('quiet since 11:30')
    w.broken['sentinel::groups::list'] = new HostError('TIMEOUT', 'no answer')
    await changed(host, 'smtp')
    await host.tick(2 * HOUR)
    expect(text(host, 'notice')).toContain('This may be out of date')
    expect(text(host, 'today')).not.toMatch(/quiet since|stopped at/)
  })

  it('is far behind: what it has still to read may not be quiet', async () => {
    const host = await on('root', {}, status(calm(), {}, { queued: 25 }))
    expect(shown(host, 'elapsed')).toBe(false)
    const widget = await home('need', 'S', {}, status(calm(), {}, { queued: 25 }))
    expect(read(widget, 'widget-quiet')).toEqual(['Nothing needs you', 'Watching, 25 still to read'])
    const near = await on('root', {}, status(calm(), {}, { queued: 24 }))
    expect(shown(near, 'elapsed')).toBe(true)
  })

  it('says of a problem whose worker is ignored that nobody reads it, not that it is quiet', async () => {
    const w = world()
    const words = async (page: string, params: object = {}) => {
      const host = await on(page, params, w)
      const said = text(host)
      host.dispose()
      return said
    }
    const wh = { id: 'grp_wh' }
    expect(await words('problem', wh)).toMatch(/Quiet since 11:30[\s\S]*It stopped by itself again/)
    w.status = { ...STATUS, ignore_services: ['inventory', 'mailer', 'checkout'] }
    const said = await words('problem', wh)
    expect(said).toContain('The last one at 11:30, its worker is ignored now.')
    expect(said).toContain('inventory, ignored now · came back today')
    const desk = await on('root', {}, w, WIDE)
    expect(read(desk, 'pick:grp_wh')).toContain('inventory, ignored now · came back')
    desk.dispose()
    const widget = await home('need', 'L', {}, w)
    expect(read(widget, 'need-row:grp_wh')).toContainEqual(
      expect.stringMatching(/^inventory, ignored now · came back, /),
    )
    widget.dispose()
    expect(said).not.toMatch(/quiet since|stopped/i)
    const first = await words('root')
    expect(first).toContain('inventory · the last one at 11:30, as last Friday, its worker is ignored now')
    expect(first).toContain('checkout, ignored now · last at 12:02')
    expect(first).not.toMatch(/quiet since|stopped|still going/i)
  })

  it('says of a closed problem whose worker is ignored that no error is read that would open it', async () => {
    const w = calm()
    const words = async (page: string, params: object = {}) => {
      const host = await on(page, params, w)
      const said = text(host)
      host.dispose()
      return said
    }
    const wh = { id: 'grp_wh' }
    expect(await words('problem', wh)).toMatch(/The next error opens it again[\s\S]*It opens by itself/)
    expect(await words('root')).toMatch(/none came back[\s\S]*not one since[\s\S]*7 more and you hear it/)
    w.status = { ...STATUS, ignore_services: ['inventory', 'mailer', 'checkout', 'queue', 'backup'] }
    const said = await words('problem', wh)
    expect(said).toContain('Its worker is ignored now')
    expect(said).not.toMatch(/opens it|opens by itself|stopped/)
    const first = await words('root')
    expect(first).toContain('Closed today, its worker is ignored now')
    expect(first).toContain('mailer · its worker is ignored now')
    expect(first).not.toMatch(/none came back|not one since|will tell|you hear it/)
    Object.assign(w.groups.wh.row, { status: 'ignored', ignore_rule: { kind: 'forever' } })
    expect(await words('problem', wh)).not.toContain('still counted')
    Object.assign(w.groups.wh.row, { status: 'resolved', resolve_until_version_change: true })
    const waits = await words('problem', wh)
    expect(waits).toContain('Closed until a new version')
    expect(waits).not.toMatch(/is counted, and stays quiet/)
  })

  it('knows of no hour of a worker that is ignored, or was, that it had no errors', async () => {
    const of = (more: object, ingest: object) => status(world(), more, ingest)
    const cell = async (w: World) => {
      const host = await on('problem', { id: 'grp_wh' }, w)
      await host.select('heat', 2, 5)
      return read(host, 'cell')[1]
    }
    const lane = async (w: World) => {
      const host = await on('day', {}, w, WIDE)
      await host.select('range', 0)
      const tracks = host.prop('lanes', 'tracks') as { id: string; detail: string }[]
      return tracks.find((t) => t.id === 'grp_reset')?.detail
    }
    const lately = { heard_since_ms: { inventory: NOW - MINUTE, backup: NOW - MINUTE } }
    const others = { heard_since_ms: { queue: NOW - MINUTE } }
    for (const [w, none, here] of [
      [() => of({}, {}), 'No errors', 'backup · none here'],
      [() => of({}, others), 'No errors', 'backup · none here'],
      [() => of({}, lately), 'None known', 'backup · none known here'],
      [() => of({ ignore_services: ['inventory', 'backup'] }, {}), 'None known', 'backup · none known here'],
    ] as const) {
      expect(await cell(w())).toBe(none)
      expect(await lane(w())).toBe(here)
    }
  })

  it('counts the quiet of all from when it hears all, and says whom it did not hear', async () => {
    const at = NOW - 5 * MINUTE
    const quiet = async (heard: object) => on('root', {}, status(calm(), {}, { heard_since_ms: heard }))
    const one = await quiet({ store: at })
    expect(one.prop('elapsed', 'at')).toBe(at)
    expect(read(one, 'quiet-gap')).toEqual([
      'It was told to ignore store until 14:21. What failed there meanwhile is not here.',
    ])
    const two = await quiet({ store: at, billing: at - HOUR })
    expect(two.prop('elapsed', 'at')).toBe(at)
    expect(read(two, 'quiet-gap')).toEqual([
      'It was told to ignore 2 workers until 14:21. What failed there meanwhile is not here.',
    ])
    // Before the last error it makes no difference.
    const past = await quiet({ store: NOW - DAY })
    expect(past.prop('elapsed', 'at')).not.toBe(NOW - DAY)
    expect(past.prop('quiet-gap', 'visible')).toBe(false)

    const hours = async (heard: object) =>
      (await on('root', {}, status(world(), {}, { heard_since_ms: heard }))).prop('hours', 'series') as unknown[]
    expect(await hours({})).not.toContain(null)
    expect(await hours({ store: at })).toContain(null)
  })

  it('names on the page of a problem its own worker only', async () => {
    const at = NOW - 5 * MINUTE
    const page = async (heard: object) =>
      read(await on('problem', { id: 'grp_smtp' }, status(world(), {}, { heard_since_ms: heard })), 'since').join('\n')
    expect(await page({ inventory: at })).not.toContain('ignore')
    expect(await page({ inventory: at, mailer: at - MINUTE })).toContain(
      'It was told to ignore mailer until 14:20. What failed there meanwhile is not here.',
    )
  })

  it('does not vouch for the time a worker was ignored, and does for the others', async () => {
    const heard = (w: World, at: number) => status(w, {}, { heard_since_ms: { mailer: at, inventory: at } })
    const closed = async (at: number) => read(await on('root', {}, heard(calm(), at)), 'closed')
    const late = await closed(NOW - MINUTE)
    expect(late).not.toContain('none came back')
    expect(late).toContain('Closed today on 1.8.0')
    expect(late.filter((t) => /not one since/.test(t))).toHaveLength(3)
    // Heard again before they were closed: every error since was read.
    const before = await closed(NOW - 2 * HOUR)
    expect(before).toContain('none came back')
    expect(before.filter((t) => /not one since/.test(t))).toHaveLength(4)

    const page = text(await on('problem', { id: 'grp_wh' }, heard(world(), NOW - MINUTE)))
    expect(page).toContain('The last one at 11:30.')
    expect(page).not.toMatch(/quiet since|stopped by itself|ignored/i)
    const list = await on('root', {}, heard(world(), NOW - MINUTE), WIDE)
    expect(read(list, 'pick:grp_stock')).toContain('checkout · stopped at 12:02')
  })

  it('cleans what is stored first: what fails meanwhile waits, and nothing is called quiet', async () => {
    const cleaning = () => {
      const w = calm()
      w.status = { ...STATUS, stored: { failures_wait: true } }
      return w
    }
    const w = cleaning()
    const host = await on('root', {}, w)
    expect(read(host, 'notice')).toEqual(['Cleaning up what is stored', 'New errors wait for it, ten minutes at most.'])
    expect(shown(host, 'elapsed')).toBe(false)
    const widget = await home('need', 'S', {}, cleaning())
    expect(read(widget, 'widget-quiet')[0]).toBe('Nothing needs you')
    expect(read(widget, 'widget-quiet').join(' ')).not.toMatch(/quiet/i)
    w.status = { ...STATUS, stored: {} }
    await host.tick(2 * MINUTE)
    expect(shown(host, 'notice')).toBe(false)
    expect(shown(host, 'elapsed')).toBe(true)
  })

  it('takes a breath: what comes meanwhile is not read yet', async () => {
    const w = status(calm(), {}, { paused_until: NOW + MINUTE })
    const host = await on('root', {}, w)
    expect(shown(host, 'elapsed')).toBe(false)
    w.status = STATUS
    await host.tick(2 * MINUTE)
    expect(shown(host, 'elapsed')).toBe(true)
  })
})

describe('a list that is cut', () => {
  it('does not count what it did not read', async () => {
    const w = big(330, 100)
    // What it does read needs nobody: an agent looked, and could not tell.
    for (const [id, g] of Object.entries(w.groups)) {
      if (['ignored', 'resolved'].includes(String(g.row.status))) continue
      Object.assign(g.row, { status: 'new', regressed_at_ms: undefined, relevant: false })
      // None of them fails now.
      g.times = g.times.map((t) => t - 3 * HOUR)
      g.row.last_seen_ms = g.times.at(-1)
      delete w.causes[id]
    }
    const host = await on('root', {}, w)
    expect(read(host, 'quiet-for')[0]).not.toBe('Nothing needs you')
    expect(text(host, 'quiet-for')).toContain('Nothing recent needs you')
    expect(text(host, 'quiet-for')).toContain('20 older problems are open too. Search finds them.')
    const [g] = Object.values(w.groups).filter((g) => g.row.status === 'new')
    g.times.push(NOW - 3000, NOW - 2000, NOW - 1000)
    g.row.last_seen_ms = NOW - 1000
    const goes = await on('root', {}, w)
    expect(read(goes, 'hero')[0]).toBe('At least 1 problem is still going')
  })

  it('says at least how many need a person', async () => {
    const w = big(330, 100)
    const host = await on('root', {}, w)
    expect(read(host, 'hero')[0]).toMatch(/^At least \d+ problems need you$/)
    expect(text(host, 'more')).toContain('20 older problems')
    const widget = await home('need', 'S', {}, w)
    expect(read(widget, 'need-count')[0]).toMatch(/^\d+\+$/)
  })

  it('of the looks does not say that nobody looked', async () => {
    const w = world()
    for (let i = 0; i < 250; i++) w.looks.push(look('reset', { id: `inv_old_${i}`, created_ms: NOW - DAY - i }))
    const cut = await home('step', 'M', {}, w)
    expect(text(cut, 'step-says')).toContain('No cause is known yet')
    const whole = await home('step', 'M')
    expect(text(whole, 'step-says')).toContain('Nobody looked yet')
    // The problem's own page asks for its own last look.
    const page = await on('problem', { id: 'grp_smtp' }, w, WIDE)
    expect(read(page, 'no-evidence')[0]).toBe('Nobody looked yet')
  })

  it('of the past says that there was more', async () => {
    const w = world()
    w.moves.smtp = Array.from({ length: 45 }, (_, i) => ({
      id: `tr_${i}`,
      from_status: i % 2 ? 'new' : 'resolved',
      to_status: i % 2 ? 'resolved' : 'new',
      reason: i % 2 ? 'resolved' : 'reopened',
      actor: 'console',
      at_ms: NOW - HOUR - i * MINUTE,
    }))
    const host = await on('problem', { id: 'grp_smtp' }, w)
    const past = (host.prop('past', 'items') as { title: string }[]).map((s) => s.title)
    expect(past).toHaveLength(12)
    expect(past.slice(-2)).toEqual(['More happened before that', 'First error, on 1.8.0'])
  })

  it('of the days calls the first only what was the first', async () => {
    const w = world()
    // Its first error ever is older than the days that are kept.
    w.groups.wh.row.first_seen_ms = at(-90, 9)
    const host = await on('problem', { id: 'grp_wh' }, w)
    const [first] = (host.prop('heat', 'cells') as { r: number; c: number }[]).filter((c) => c.r === 0)
    await host.select('heat', first.r, first.c)
    expect(text(host, 'cell')).not.toContain('The first time')
  })

  it('of the found says how many more there are, and does not answer before the worker', async () => {
    const w = big(120, 100)
    const host = await on('root', {}, w)
    await host.press('search')
    await host.type('query', 'zebra')
    expect(read(host, 'none')[0]).toBe('Looking…')
    await host.tick(400)
    expect(read(host, 'none')[0]).toBe('No problem says that')
    w.broken['sentinel::groups::list'] = new HostError('TIMEOUT', 'no answer')
    await host.type('query', 'zebras')
    await host.tick(400)
    expect(read(host, 'none')[0]).toBe('Couldn’t look in all of them')
  })
})

describe('a problem that is still being read', () => {
  it('whose cause is known does not ask to find it out', async () => {
    const calls = { 'sentinel::groups::get': () => new Promise<never>(() => {}) }
    const host = await on('problem', { id: 'grp_wh' }, world(), { calls })
    expect(shown(host, 'find-out')).toBe(false)
    expect(host.prop('fix', 'enabled')).toBe(false)
    const other = await on('problem', { id: 'grp_smtp' }, world(), { calls })
    expect(shown(other, 'find-out')).toBe(true)
  })
})
