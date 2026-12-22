/** Nothing needs a person, and what is silenced (N12): it is quiet because all is well, not because it isn't watching. */
import { describe, expect, it } from 'vitest'
import { HOUR, MINUTE } from '../src/model/time'
import { NOW, STATUS } from './data'
import { called, changed, read, world } from './fake'
import { home, isOpen, on, shown, WIDE } from './kit'

/** The shop once everything was closed. */
function calm() {
  const w = world()
  for (const id of ['smtp', 'wh', 'stock', 'gave', 'reset'])
    w.groups[id].row = {
      ...w.groups[id].row,
      status: 'resolved',
      resolved_at_ms: NOW - 3 * MINUTE,
      resolved_version: w.groups[id].row.last_version,
      regressed_at_ms: undefined,
    }
  return w
}

describe('a quiet day', () => {
  it('says for how long, that it watches, what was closed and what is silenced', async () => {
    const host = await on('root', {}, calm())
    expect(shown(host, 'hero')).toBe(false)
    expect(read(host, 'quiet-for')).toEqual(
      expect.arrayContaining([
        'QUIET FOR',
        'Nothing needs you',
        'The last error was “SMTP 421 too many connections” in mailer.',
      ]),
    )
    expect(host.prop('elapsed', 'at')).toBe(NOW - 4 * MINUTE)
    expect(read(host, 'watching')).toEqual(['It is watching', '412 failures read since it started, none lost'])
    expect(read(host, 'closed')).toContain('It comes on Fridays: the next one will tell')
    expect(read(host, 'silenced-list')[0]).toBe('SILENCED')
  })

  it('still has the day a touch away', async () => {
    const host = await on('root', {}, calm())
    await host.press('last-day')
    expect(read(host).slice(0, 1)).toEqual(['The last 24 hours'])
    expect(shown(host, 'hours')).toBe(true)
  })

  it('does not say it watches when it does not', async () => {
    const w = calm()
    w.status = { ...STATUS, sources: { trace: false, log: false } }
    const host = await on('root', {}, w)
    expect(read(host, 'watching').join(' ')).not.toContain('It is watching')
  })

  it('says how many errors were lost before it read them', async () => {
    const w = calm()
    w.status = { ...STATUS, ingest: { ...(STATUS.ingest as object), lost_total: 7 } }
    const host = await on('root', {}, w)
    expect(read(host, 'watching').join(' ')).toContain('7')
    expect(read(host, 'watching').join(' ')).not.toContain('none lost')
  })
})

describe('a day on which nobody is asked for anything', () => {
  /** One that fails now and that an agent could not explain; the rest is closed. */
  const failing = () => {
    const w = calm()
    const g = w.groups.reset
    g.times.push(...[4, 3, 2, 1].map((m) => NOW - m * 15_000))
    Object.assign(g.row, { status: 'new', resolved_at_ms: undefined, last_seen_ms: NOW - 15_000 })
    return w
  }
  const text = (host: Parameters<typeof read>[0], target?: string) => read(host, target).join('\n')

  it('is not quiet while an open problem goes on', async () => {
    const host = await on('root', {}, failing())
    expect(shown(host, 'elapsed')).toBe(false)
    expect(read(host, 'hero')).toEqual(['1 problem is still going', 'An agent looked, and found no cause.'])
    expect(read(host, 'also')).toContain('Connection reset by peer')
    const desk = await on('root', {}, failing(), WIDE)
    expect(shown(desk, 'elapsed')).toBe(false)
    expect(read(desk, 'desk-hero')).toEqual(['1 problem is still going'])
    expect(read(desk, 'quiet-for')[0]).toBe('1 problem is still going')
    for (const [id, size] of [
      ['need', 'S'],
      ['need', 'L'],
      ['step', 'M'],
    ] as const) {
      const widget = await home(id, size, {}, failing())
      expect(text(widget, 'widget-quiet'), `${id} ${size}`).toContain('1 problem is still going')
      expect(text(widget, 'widget-quiet'), `${id} ${size}`).not.toMatch(/quiet for|nothing needs you/i)
    }
  })

  it('is not quiet while one that came back is open, whoever has its fix', async () => {
    const w = calm()
    Object.assign(w.groups.wh.row, {
      status: 'regressed',
      resolved_at_ms: NOW - 2 * HOUR,
      regressed_at_ms: NOW - HOUR,
      link: { url: 'https://example.com/pull/7', at_ms: NOW - MINUTE },
    })
    const host = await on('root', {}, w)
    expect(shown(host, 'elapsed')).toBe(false)
    expect(read(host, 'hero')).toEqual(['1 problem came back', 'Its fix is linked.'])
  })

  it('says how many go on, and that one not worth a look is no call for a person', async () => {
    const w = failing()
    const g = w.groups.smtp
    g.times.push(NOW - 20_000, NOW - 10_000)
    Object.assign(g.row, { status: 'new', relevant: false, resolved_at_ms: undefined, last_seen_ms: NOW - 10_000 })
    const host = await on('root', {}, w)
    expect(read(host, 'hero')).toEqual(['2 problems are still going', 'None of them waits for you.'])
    expect(shown(host, 'need:grp_smtp')).toBe(false)
    expect(read(host, 'noise')).toContain('SMTP 421 too many connections')
  })

  it('lists what is open and calm, under how long it has been quiet', async () => {
    const w = calm()
    Object.assign(w.groups.reset.row, { status: 'new', resolved_at_ms: undefined })
    const host = await on('root', {}, w)
    expect(shown(host, 'elapsed')).toBe(true)
    expect(read(host, 'also')).toContain('Connection reset by peer')
  })
})

describe('what it watches', () => {
  it('names the code an agent can read, and the folder that is missing', async () => {
    const host = await on('quiet')
    await host.press('watching')
    expect(isOpen(host, 'watches')).toBe(true)
    expect(read(host, 'repositories')).toEqual([
      'CODE AN AGENT CAN READ',
      'acme/shop',
      'inventory, checkout, billing, mailer and backup',
      'found',
      'acme/queue-rules',
      'The folder is not on this machine',
      'missing',
    ])
  })
})

describe('the silenced ones', () => {
  it('say how far each is from coming back, the closest first', async () => {
    const host = await on('quiet')
    expect(read(host, 'silenced-list')).toEqual([
      'SILENCED',
      '3, still counted',
      'Address not found',
      'mailer · 7 more and you hear it',
      '43 of 50',
      'Card declined by the bank',
      'checkout · until 500 more',
      '212 of 500',
      'Unknown coupon',
      'checkout · for good',
      '1,204',
    ])
    expect(host.prop('silent-bar:grp_addr', 'value')).toBeCloseTo(0.86)
    expect(shown(host, 'silent-bar:grp_coupon')).toBe(false)
  })

  it('of an ignored worker are not counted, and come after those that can come back', async () => {
    const w = world()
    w.status = { ...STATUS, ignore_services: ['mailer'] }
    const host = await on('quiet', {}, w)
    expect(read(host, 'silenced-list')).toEqual([
      'SILENCED',
      '2, still counted · 1 of an ignored worker',
      'Card declined by the bank',
      'checkout · until 500 more',
      '212 of 500',
      'Unknown coupon',
      'checkout · for good',
      '1,204',
      'Address not found',
      'mailer · its worker is ignored now',
    ])
    expect(shown(host, 'silent-bar:grp_addr')).toBe(false)
    expect(shown(host, 'silent-bar:grp_card')).toBe(true)
    w.status = { ...STATUS, ignore_services: ['mailer', 'checkout'] }
    const none = await on('quiet', {}, w)
    expect(read(none, 'silenced-list')[1]).toBe('3 of ignored workers')
    expect(none.prop('quiet-page', 'subtitle')).toBe('São Paulo time')
  })

  it('are heard again, with a way back', async () => {
    const host = await on('quiet')
    await host.press('silent:grp_addr')
    await host.press('hear:grp_addr')
    expect(called(host, 'sentinel::groups::unignore')).toEqual([{ group_id: 'grp_addr' }])
    await changed(host, 'addr')
    expect(shown(host, 'silent:grp_addr')).toBe(false)
    expect(host.toasts.at(-1)?.text).toBe('Address not found is open again')
  })

  it('change where the sentence is', async () => {
    const host = await on('quiet')
    await host.press('silent:grp_card')
    await host.press('change:grp_card')
    expect(read(host).join(' ')).toContain('Change its silence')
  })

  it('of an older worker say the count, and not how far', async () => {
    // It does not say what the silence counts from.
    const w = world()
    delete w.groups.addr.row.ignore_baseline
    const host = await on('quiet', {}, w)
    expect(read(host, 'silent:grp_addr').join(' ')).not.toMatch(/ of 50/)
    expect(shown(host, 'silent-bar:grp_addr')).toBe(false)
  })
})
