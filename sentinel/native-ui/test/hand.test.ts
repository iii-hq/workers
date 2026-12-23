/** What is under the person's hand: a reading that comes meanwhile does not change it, and a press does its thing once. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { HOUR, MINUTE, SECOND } from '../src/model/time'
import { look, NOW } from './data'
import { called, changed, read, type World, world } from './fake'
import { home, on, shown, tagged, WIDE } from './kit'

/** One that was closed, and comes back now, again and again: it ranks before all the others. */
const urgent = (w: World, id = 'stock') => {
  const g = w.groups[id]
  g.times.push(...[6, 5, 4, 3, 2, 1].map((m) => NOW - m * 1000))
  Object.assign(g.row, { status: 'regressed', regressed_at_ms: NOW - 6000, last_seen_ms: NOW - 1000 })
  delete w.causes.wh
  Object.assign(w.groups.wh.row, { diagnosis: undefined })
}
/** Two that need a person, none with a cause; the third, quiet. */
const two = () => {
  const w = world()
  for (const id of ['stock', 'gave', 'reset']) w.groups[id].row.status = 'resolved'
  return w
}
const needs = (host: TestHost) =>
  tagged(host, 'need:')
    .map((n) => String(n.props?.testTag).slice('need:grp_'.length))
    .filter((id) => id)
/** Holds the answers of `fn` from the moment it is shut until it is opened. */
function gate(w: World, fn: string) {
  let open: (() => void) | null = null
  let wait: Promise<void> | null = null
  w.hold = (asked) => (asked === fn && wait ? wait : undefined)
  return {
    shut: () => {
      wait = new Promise((go) => {
        open = go
      })
    },
    open: () => {
      wait = null
      open?.()
    },
  }
}

describe('a reading that ranks another first', () => {
  it('leaves the cards of the first page where they are, and puts it after them', async () => {
    const w = two()
    const host = await on('root', {}, w)
    expect(needs(host)).toEqual(['smtp', 'wh'])
    // It is quieter than the one that came last.
    urgent(w)
    w.groups.smtp.times = w.groups.smtp.times.map((t) => t - 3 * HOUR)
    w.groups.smtp.row.last_seen_ms = w.groups.smtp.times.at(-1)
    await changed(host, 'stock')
    expect(needs(host)).toEqual(['smtp', 'wh', 'stock'])
    // Out of sight there is no hand over it: the most urgent is first again.
    await host.env({ visible: false })
    await host.env({ visible: true })
    expect(needs(host)[0]).toBe('stock')
  })

  it('keeps the one shown on a desk, and what is pressed is done to it', async () => {
    const w = two()
    const host = await on('root', {}, w, WIDE)
    expect(read(host, 'desk-title')).toEqual(['SMTP 421 too many connections'])
    urgent(w)
    w.groups.smtp.times = w.groups.smtp.times.map((t) => t - 3 * HOUR)
    w.groups.smtp.row.last_seen_ms = w.groups.smtp.times.at(-1)
    await changed(host, 'stock')
    expect(tagged(host, 'pick:')[0].props?.testTag).toBe('pick:grp_stock')
    expect(read(host, 'desk-title')).toEqual(['SMTP 421 too many connections'])
    await host.press('find-out')
    expect(called(host, 'sentinel::investigate')).toEqual([{ group_id: 'grp_smtp' }])
  })

  it('comes back to the one it was left from, though another ranks before it by then', async () => {
    let page = 0
    const ways: [string, (host: TestHost) => Promise<unknown>, (host: TestHost) => Promise<unknown>][] = [
      [
        'handed to a chat',
        async (host) => {
          await host.press('fix')
          await host.env({ visible: false })
        },
        (host) => host.env({ visible: true }),
      ],
      [
        'an error of it opened',
        async (host) => {
          page = await host.mount('error', { id: 'grp_wh', error: 'occ_wh_0' })
        },
        (host) => host.unmount(page),
      ],
      ['the lanes looked at', (host) => host.shortcut('l'), (host) => host.shortcut('l')],
      ...(['link', 'conversation'] as const).map((tag): (typeof ways)[number] => [
        tag,
        async (host) => {
          await host.press(tag)
          await host.env({ visible: false })
        },
        (host) => host.env({ visible: true }),
      ]),
    ]
    for (const [why, leave, back] of ways) {
      const w = two()
      if (why === 'link')
        w.groups.wh.row.link = { url: 'https://github.com/acme/shop/pull/7', title: 'Ask in turns', at_ms: 0 }
      if (why === 'conversation') {
        w.groups.wh.row.status = 'investigating'
        w.looks.unshift(look('wh', { status: 'running', created_ms: NOW - 9000, finished_ms: undefined }))
      }
      w.groups.smtp.row.status = 'resolved'
      const host = await on('root', {}, w, WIDE)
      expect(read(host, 'desk-title')).toEqual(['warehouse-api sent no reply'])
      const g = w.groups.stock
      g.times.push(...[3, 2, 1].map((s) => host.clock - s * SECOND))
      Object.assign(g.row, { status: 'regressed', regressed_at_ms: host.clock - 3000, last_seen_ms: host.clock - 1000 })
      await changed(host, 'stock')
      await leave(host)
      await changed(host, 'stock')
      await back(host)
      expect(tagged(host, 'pick:')[0].props?.testTag, why).toBe('pick:grp_stock')
      expect(read(host, 'desk-title'), why).toEqual(['warehouse-api sent no reply'])
      host.dispose()
    }
  })

  it('a window out of sight is no pick: it begins with what ranks first', async () => {
    const w = two()
    const host = await on('root', {}, w, WIDE)
    expect(read(host, 'desk-title')).toEqual(['SMTP 421 too many connections'])
    urgent(w)
    w.groups.smtp.times = w.groups.smtp.times.map((t) => t - 3 * HOUR)
    w.groups.smtp.row.last_seen_ms = w.groups.smtp.times.at(-1)
    await changed(host, 'stock')
    expect(read(host, 'desk-title')).toEqual(['SMTP 421 too many connections'])
    await host.env({ visible: false })
    await host.env({ visible: true })
    expect(read(host, 'desk-title')).toEqual([read(host, 'pick:grp_stock')[0]])
  })

  it('keeps the one shown on a desk also when somebody else closed it', async () => {
    const w = two()
    const host = await on('root', {}, w, WIDE)
    w.groups.smtp.row.status = 'resolved'
    await changed(host, 'smtp')
    expect(read(host, 'desk-title')).toEqual(['SMTP 421 too many connections'])
    expect(shown(host, 'closed-bar')).toBe(true)
  })

  it('keeps the lane that is picked by itself', async () => {
    for (const options of [{}, WIDE]) {
      const w = two()
      const host = await on('day', {}, w, options)
      const first = host.prop('lanes', 'selected')
      urgent(w)
      await changed(host, 'stock')
      expect(host.prop('lanes', 'selected')).toBe(first)
    }
  })

  it('keeps the one of Next step, and the rows of Need you', async () => {
    for (const [id, size] of [
      ['step', 'M'],
      ['need', 'L'],
    ] as const) {
      const w = two()
      const host = await home(id, size, {}, w)
      const before = read(host, id === 'step' ? 'step' : 'need').filter(
        (t) => t.includes('SMTP') || t.includes('reply'),
      )
      urgent(w)
      w.groups.smtp.times = w.groups.smtp.times.map((t) => t - 3 * HOUR)
      w.groups.smtp.row.last_seen_ms = w.groups.smtp.times.at(-1)
      await changed(host, 'stock')
      const after = read(host, id).filter((t) => t.includes('SMTP') || t.includes('reply'))
      expect(after, id).toEqual(before)
      if (id === 'need') expect(read(host, 'need-foot')).toEqual(['1 more needs you, still going'])
    }
  })
})

describe('when the one shown had to go', () => {
  it('no press is taken for the one in its place until it could be seen', async () => {
    const w = two()
    const host = await home('step', 'M', {}, w)
    w.groups.smtp.row.status = 'resolved'
    // The event, and then the reading: without the half second `changed` lets go by.
    const g = gate(w, 'sentinel::groups::list')
    g.shut()
    await changed(host, 'smtp')
    g.open()
    await host.tick(1)
    expect(read(host, 'step')).toContain('warehouse-api sent no reply')
    expect(host.prop('step-go', 'enabled')).toBe(false)
    await host.tick(SECOND)
    expect(host.prop('step-go', 'enabled')).not.toBe(false)
  })

  it('the one the person asked for can be pressed at once', async () => {
    const host = await home('step', 'M')
    await host.press('step-next')
    expect(host.prop('step-go', 'enabled')).not.toBe(false)
  })

  it('the lane picked is the one its card is about', async () => {
    const host = await on('day')
    await host.select('lanes', 'grp_wh')
    expect(shown(host, 'need:grp_wh')).toBe(true)
    await host.press('need:grp_wh')
    expect(host.find('problem').props?.title).toBe('warehouse-api sent no reply')
  })
})

describe('a press', () => {
  it('is done once, until the problem was read again', async () => {
    for (const [press, page, options, fn] of [
      ['find-out:grp_smtp', 'root', {}, 'sentinel::investigate'],
      ['solved:grp_wh', 'root', {}, 'sentinel::groups::resolve'],
      ['find-out', 'root', WIDE, 'sentinel::investigate'],
    ] as const) {
      const w = world()
      const g = gate(w, 'sentinel::groups::list')
      const host = await on(page, {}, w, options)
      g.shut()
      await host.press(press)
      const times = called(host, fn).length
      expect(times, press).toBeGreaterThan(0)
      // The worker did it; this screen has not seen it yet.
      if (shown(host, press)) {
        expect(host.prop(press, 'loading') || host.prop(press, 'enabled') === false).toBe(true)
        // A second one that was on its way already.
        await host.emit(press, 'press')
      }
      g.open()
      await host.tick(200)
      expect(called(host, fn), press).toHaveLength(times)
    }
  })

  it('is free again when the worker refused it', async () => {
    const w = world()
    const host = await on('root', {}, w)
    Object.assign(w.groups.smtp.row, { status: 'investigating' })
    await host.press('silence:grp_smtp')
    await host.press('silence-some')
    w.groups.smtp.row.status = 'new'
    await changed(host, 'smtp')
    expect(host.prop('find-out:grp_smtp', 'enabled')).not.toBe(false)
  })

  it('is not shown undone by a reading that began before it', async () => {
    const w = world()
    const g = gate(w, 'sentinel::investigations::list')
    const host = await on('root', {}, w)
    // One is on its way, with the problem as it was.
    g.shut()
    await changed(host, 'reset')
    await host.press('solved:grp_wh')
    g.open()
    await host.tick(1)
    await host.tick(500)
    expect(shown(host, 'need:grp_wh')).toBe(false)
    expect(shown(host, 'done:grp_wh')).toBe(true)
  })
})

describe('what a sheet asks', () => {
  it('about closing the others is what it showed when it opened', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_wh' }, w)
    await host.press('solved')
    expect(read(host, 'solved-sheet')).toContain('Close the 2 with the same cause too')
    w.groups.gave.row.status = 'resolved'
    await changed(host, 'gave')
    expect(read(host, 'solved-sheet')).toContain('Close the 2 with the same cause too')
    await host.press('solved-act')
    // Of the two, one was closed by somebody else.
    expect(read(host, 'closed-bar')[0]).toBe('Closed')
  })

  it('an agent keeps what was written, through a reading and through closing it', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_wh' }, w)
    await host.press('fix')
    await host.type('fix-text', 'Do it with a queue instead.')
    await changed(host, 'wh')
    expect(host.prop('fix-text', 'value')).toBe('Do it with a queue instead.')
    await host.emit('fix-sheet', 'dismiss')
    await host.press('fix')
    expect(host.prop('fix-text', 'value')).toBe('Do it with a queue instead.')
    await host.press('fix-send')
    // Sent: the next one begins anew.
    await changed(host, 'wh')
  })

  it('from which error is the one it named, and the hint stays', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_reset' }, w)
    await host.press('look-again')
    const named = read(host, 'again-sheet')
    await host.type('again-hint', 'the disk was full')
    w.groups.reset.times.push(NOW - MINUTE)
    w.groups.reset.row.last_seen_ms = NOW - MINUTE
    await changed(host, 'reset', 'occurrence')
    await host.tick(2500)
    expect(read(host, 'again-sheet')).toEqual(named)
    expect(host.prop('again-hint', 'value')).toBe('the disk was full')
    await host.press('again-act')
    expect(called(host, 'sentinel::investigate')[0]).toMatchObject({ hypothesis: 'the disk was full' })
  })
})
