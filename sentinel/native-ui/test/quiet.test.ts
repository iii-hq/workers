/** Nothing needs a person, and what is silenced (N12): it is quiet because all is well, not because it isn't watching. */
import { describe, expect, it } from 'vitest'
import { MINUTE } from '../src/model/time'
import { NOW, STATUS } from './data'
import { called, changed, read, world } from './fake'
import { isOpen, on, shown } from './kit'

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
    w.status = { ...STATUS, ingest: { ...(STATUS.ingest as object), lost_before_capture: 7 } }
    const host = await on('root', {}, w)
    expect(read(host, 'watching').join(' ')).toContain('7')
    expect(read(host, 'watching').join(' ')).not.toContain('none lost')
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
