/** What needs a person now (N11): the first thing on the screen, with what to do about each. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { DAY, HOUR, MINUTE } from '../src/model/time'
import { look, NOW, STATUS } from './data'
import { called, changed, fails, read, world } from './fake'
import { isOpen, on, shown } from './kit'

describe('what needs a person', () => {
  it('is what goes on and what came back, with what to do about each', async () => {
    const host = await on('root')
    expect(read(host).slice(0, 2)).toEqual(['Sentinel', 'Friday 18 December · São Paulo time'])
    expect(read(host, 'hero')).toEqual(['2 problems need you', 'One is still going, one came back.'])
    expect(read(host, 'need:grp_smtp')).toEqual([
      'Still going',
      'new today, since 13:11',
      '9 errors',
      'SMTP 421 too many connections',
      'mailer · one every 9 min, the last one',
      'Find out why',
      'Silence',
    ])
    expect(host.find('need:grp_smtp').props?.tone).toBe('danger')
    expect(read(host, 'need:grp_wh')).toEqual([
      'Came back',
      'you closed it Monday',
      '41 errors',
      'warehouse-api sent no reply',
      'inventory · quiet since 11:30, as last Friday. The cause is found: inventory asks warehouse-api for all 40 items at the same moment, once each.',
      'See why and fix it',
      'Solved',
    ])
    expect(host.find('need:grp_wh').props?.tone).toBe('warning')
  })

  it('leaves the ones an agent explains by another, and those with no cause, under them', async () => {
    const host = await on('root')
    expect(read(host, 'with:grp_wh')).toEqual([
      'CAME WITH “warehouse-api sent no reply”',
      'the agent says so',
      'Stock is too old, order held',
      'checkout · stopped at 12:02',
      '17',
      'inventory.sync gave up after 3 tries',
      'queue · all at 11:31',
      '3',
    ])
    expect(read(host, 'also')).toEqual([
      'ALSO OPEN',
      'Connection reset by peer',
      'backup · 1 a night, no cause found',
      '1',
    ])
    expect(read(host, 'silenced')).toEqual(['3 silenced', 'Address not found is close to coming back, 43 of 50'])
  })

  it('does not say that what is closed comes back when its worker is ignored', async () => {
    for (const [ignored, end] of [
      [[], '.'],
      [['mailer'], ', unless its worker is ignored.'],
    ] as const) {
      const w = world()
      for (const id of ['wh', 'stock', 'gave']) w.groups[id].row.status = 'resolved'
      w.status = { ...STATUS, ignore_services: ignored }
      const host = await on('root', {}, w)
      await host.press('silence:grp_smtp')
      await host.press('silence-some')
      expect(read(host, 'hero')).toEqual([
        'Nothing needs you',
        `What you closed or silenced comes back by itself if it has to${end}`,
      ])
      host.dispose()
    }
  })

  it('says apart how many silenced ones are of an ignored worker', async () => {
    const w = world()
    for (const [ignored, said] of [
      [['mailer'], ['2 silenced, and 1 of an ignored worker', 'All still counted']],
      [['checkout'], ['1 silenced, and 2 of an ignored worker', 'Address not found is close to coming back, 43 of 50']],
      [['checkout', 'mailer'], ['Silenced: 3 of ignored workers']],
    ]) {
      w.status = { ...STATUS, ignore_services: ignored }
      const host = await on('root', {}, w)
      expect(read(host, 'silenced')).toEqual(said)
      host.dispose()
    }
  })

  it('does not call a proposal to look again a cause', async () => {
    // The agent wrote what to do, and that it does not know why.
    const host = await on('root')
    expect(shown(host, 'need:grp_reset')).toBe(false)
  })

  it('keeps apart what sentinel says is not worth a look', async () => {
    const w = world()
    w.groups.reset.row.relevant = false
    const host = await on('root', {}, w)
    expect(read(host, 'noise')).toContain('Connection reset by peer')
    expect(shown(host, 'also')).toBe(false)
  })

  it('does not hide one that came back under the one it once came with', async () => {
    const w = world()
    expect(shown(await on('root', {}, w), 'need:grp_stock')).toBe(false)
    Object.assign(w.groups.stock.row, {
      status: 'regressed',
      resolved_at_ms: NOW - 2 * DAY,
      regressed_at_ms: NOW - HOUR,
    })
    const host = await on('root', {}, w)
    expect(shown(host, 'need:grp_stock')).toBe(true)
    expect(read(host, 'with:grp_wh')).not.toContain('Stock is too old, order held')
  })

  it('is told again when an error comes, without a reading for each', async () => {
    const w = world()
    const host = await on('root', {}, w)
    const before = called(host, 'sentinel::groups::list').length
    for (let i = 0; i < 5; i++) {
      fails(host, w, 'smtp')
      await changed(host, 'smtp', 'occurrence')
    }
    await host.tick(2500)
    expect(read(host, 'need:grp_smtp')).toContain('14 errors')
    // Two lists a reading: five errors in half a second are not five readings.
    expect(called(host, 'sentinel::groups::list').length - before).toBeLessThanOrEqual(6)
  })

  it('falls quiet by itself', async () => {
    const host = await on('root')
    await host.tick(2 * HOUR)
    expect(read(host, 'need:grp_smtp')).not.toContain('Still going')
    expect(read(host, 'hero')[1]).not.toContain('still going')
  })
})

describe('the buttons of a problem', () => {
  it('start an agent, and go to where it is seen working', async () => {
    const host = await on('root')
    await host.press('find-out:grp_smtp')
    expect(called(host, 'sentinel::investigate')).toEqual([{ group_id: 'grp_smtp' }])
    expect(shown(host, 'problem')).toBe(true)
  })

  it('say why an agent did not start, and stay', async () => {
    const w = world()
    w.broken['sentinel::investigate'] = new HostError(
      'invocation_failed',
      'sentinel/harness_unavailable: no agent worker',
    )
    const host = await on('root', {}, w)
    await host.press('find-out:grp_smtp')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    expect(host.toasts.at(-1)?.text).toContain('Couldn’t start an agent')
    expect(shown(host, 'problem')).toBe(false)
  })

  it('ask for a model when the configuration names none, and start with the one picked', async () => {
    const offers = [
      { model: 'large-2', provider: 'acme', name: 'Large 2' },
      { model: 'small-1', provider: 'norte', name: 'Small 1' },
    ]
    const host = await on('root', {}, world({ offers }), { ui: { actionMenu: () => 1 } })
    await host.press('find-out:grp_smtp')
    expect(host.menus).toMatchObject([
      {
        title: 'Which model looks into it?',
        actions: [
          { label: 'Large 2', hint: 'acme' },
          { label: 'Small 1', hint: 'norte' },
        ],
      },
    ])
    expect(called(host, 'sentinel::investigate')).toEqual([
      { group_id: 'grp_smtp' },
      { group_id: 'grp_smtp', model: 'small-1', provider: 'norte' },
    ])
    expect(host.toasts).toEqual([])
    expect(shown(host, 'problem')).toBe(true)
  })

  it('start nothing when the person leaves the models, and say so when there is none', async () => {
    const left = await on('root', {}, world({ offers: [{ model: 'm', provider: 'acme', name: 'M' }] }))
    await left.press('find-out:grp_smtp')
    expect(called(left, 'sentinel::investigate')).toEqual([{ group_id: 'grp_smtp' }])
    expect([left.toasts, shown(left, 'problem')]).toEqual([[], false])
    left.dispose()

    const none = await on('root', {}, world({ offers: [] }))
    await none.press('find-out:grp_smtp')
    expect(none.toasts.at(-1)?.text).toContain('no provider offers one')
    none.dispose()

    const w = world({ offers: [] })
    w.broken['sentinel::investigate::models'] = new HostError('function_not_found', 'no such function')
    const older = await on('root', {}, w)
    await older.press('find-out:grp_smtp')
    expect(older.toasts.at(-1)?.text).toContain('Choose one in the sentinel worker’s configuration')
  })

  it('silence one until it happens some more times, with its way back in its place', async () => {
    const host = await on('root')
    await host.press('silence:grp_smtp')
    expect(isOpen(host, 'silence-sheet')).toBe(true)
    expect(read(host, 'silence-sheet')).toEqual([
      'Silence it until',
      'SMTP 421 too many connections. It is still counted.',
      'It happens 50 more times',
      'About 7 hours, at its pace',
      'A new version of mailer runs',
      'Now it is 1.8.0',
      'For good',
      'You can still find it under Silenced',
    ])
    await host.press('silence-some')
    expect(called(host, 'sentinel::groups::ignore')).toEqual([
      { group_id: 'grp_smtp', rule: { kind: 'occurrences', count: 50 } },
    ])
    await changed(host, 'smtp')
    expect(isOpen(host, 'silence-sheet')).toBe(false)
    expect(read(host, 'hero')[0]).toBe('1 problem needs you')
    expect(read(host, 'done:grp_smtp')).toContain('Silent until 50 more')

    await host.press('undo:grp_smtp')
    await changed(host, 'smtp')
    expect(called(host, 'sentinel::groups::undo')).toEqual([{ group_id: 'grp_smtp' }])
    expect(read(host, 'hero')[0]).toBe('2 problems need you')
    expect(shown(host, 'done:grp_smtp')).toBe(false)
  })

  it('does not say that it counts one whose worker is ignored', async () => {
    const w = world()
    w.status = { ...STATUS, ignore_services: ['mailer'] }
    const host = await on('root', {}, w)
    await host.press('silence:grp_smtp')
    expect(read(host, 'silence-sheet')).toContain('SMTP 421 too many connections. Its worker is ignored now.')
  })

  it('close one with those that came with it', async () => {
    const host = await on('root')
    await host.press('solved:grp_wh')
    const sheet = host.findAll('solved-sheet').length ? 'solved-sheet' : null
    if (sheet) await host.press('solved-act')
    expect(called(host, 'sentinel::groups::resolve').map((p) => p.group_id)).toContain('grp_wh')
    await changed(host, 'wh')
    expect(read(host, 'done:grp_wh').join(' ')).toContain('Closed')
  })
})

describe('the last 24 hours', () => {
  it('begin at the hour with the most errors, and say which problems they were of', async () => {
    const host = await on('root')
    expect(read(host, 'last-day').slice(0, 2)).toEqual(['LAST 24 HOURS', '71 errors'])
    expect(host.prop('hours', 'series')).toHaveLength(24)
    expect(read(host, 'hour')).toEqual([
      '11:00 to 12:00',
      '58 errors',
      'warehouse-api sent no reply',
      '40',
      'Stock is too old, order held',
      '15',
      'inventory.sync gave up after 3 tries',
      '3',
    ])
    await host.select('hours', 23)
    expect(read(host, 'hour').slice(0, 1)).toEqual(['14:00 to 15:00'])
    expect(read(host, 'hour')).toContain('SMTP 421 too many connections')
    expect(read(host, 'hour')).not.toContain('Address not found')
  })
})

describe('an agent at work', () => {
  it('takes the problem from those that wait for a person', async () => {
    const w = world()
    w.groups.smtp.row.status = 'investigating'
    w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW - 38_000, finished_ms: undefined }))
    const host = await on('root', {}, w)
    expect(read(host, 'hero')).toEqual(['1 problem needs you', 'It came back, and is quiet now.'])
    expect(read(host, 'looking:grp_smtp')).toEqual(['An agent is looking', 'SMTP 421 too many connections', 'mailer'])
    expect(host.prop('looking:grp_smtp', 'tone')).not.toBe('danger')
  })
})

describe('a search', () => {
  it('finds by the title, the worker and the function, silenced and closed ones too', async () => {
    const host = await on('root')
    await host.press('search')
    await host.type('query', 'mailer')
    await host.tick(400)
    expect(read(host, 'found')).toEqual(expect.arrayContaining(['SMTP 421 too many connections', 'Address not found']))
    expect(read(host, 'found')).not.toContain('Connection reset by peer')
    await host.type('query', 'zzz')
    await host.tick(400)
    expect(shown(host, 'none')).toBe(true)
    await host.press('search')
    expect(shown(host, 'found')).toBe(false)
  })
})

describe('what cannot be known is said', () => {
  it('when the worker does not answer', async () => {
    const w = world({ broken: { 'sentinel::groups::list': new HostError('TIMEOUT', 'no answer') } })
    const host = await on('root', {}, w)
    expect(read(host).join(' ')).toContain('no answer')
    expect(shown(host, 'hero')).toBe(false)
    w.broken = {}
    await changed(host, 'smtp')
    expect(read(host, 'hero')[0]).toBe('2 problems need you')
  })

  it('when an older worker has no hours: the problems are still there, and nothing is called quiet', async () => {
    const w = world({
      broken: { 'sentinel::groups::activity': new HostError('function_not_found', 'function_not_found') },
    })
    const host = await on('root', {}, w)
    expect(read(host).join(' ')).toContain('The hours are missing')
    expect(read(host)).toContain('SMTP 421 too many connections')
    // Its last error is 4 minutes old: whether it goes on is not known.
    expect(read(host, 'need:grp_smtp')).toContain('mailer · the last one at 17:22')
    expect(read(host).join(' ')).not.toMatch(/still going|No errors/)
  })

  it('offline: what was read stays, and nothing can be sent', async () => {
    const host = await on('root')
    await host.env({ online: false })
    expect(read(host, 'hero')[0]).toBe('2 problems need you')
    expect(host.prop('find-out:grp_smtp', 'enabled')).toBe(false)
    expect(host.prop('silence:grp_smtp', 'enabled')).toBe(false)
  })
})

it('reads an error a minute from now as it comes', async () => {
  const w = world()
  const host = await on('root', {}, w)
  await host.tick(MINUTE)
  fails(host, w, 'wh')
  await changed(host, 'wh', 'occurrence')
  await host.tick(2500)
  expect(read(host, 'need:grp_wh')).toContain('42 errors')
})
