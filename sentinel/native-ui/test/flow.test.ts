/** Errors that keep coming, answers that come late, and a worker that stops to answer. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { MINUTE, SECOND } from '../src/model/time'
import { big } from './big'
import { NOW, STATUS } from './data'
import { called, changed, failedAt, fails, read, slow, type World, world } from './fake'
import { home, on, shown } from './kit'

const LIST = 'sentinel::groups::list'
const text = (host: TestHost, target?: string) => read(host, target).join('\n')
/** How many need a person, as the page says it. */
const needing = (host: TestHost) => Number(/(\d+) problems? needs? you/.exec(text(host, 'hero'))?.[1])
/** One problem more, that nobody saw before. */
const another = (w: World, from: World, n: number, at: number) => {
  const g = from.groups[`b${n}`]
  w.groups[`b${n}`] = g
  g.times = [at]
  Object.assign(g.row, { status: 'new', relevant: true, first_seen_ms: at, last_seen_ms: at, occurrence_count: 1 })
}

describe('new problems that keep coming, from a worker that takes its time', () => {
  it('are on the page while they come, and it does not ask for more than it can read', async () => {
    const w = world()
    const host = await on('root', {}, w)
    const before = needing(host)
    const { pass } = slow(w, 250)
    const from = big(60)
    let n = 0
    const asked = called(host, LIST).length
    await pass(host, 10 * SECOND, async (gone) => {
      if (gone % 200) return
      another(w, from, n, host.clock)
      await host.emitObserved('sentinel::on-group-changed', {
        op: 'created',
        group_id: `grp_b${n++}`,
        status: 'new',
        occurrence_count: 1,
      } as never)
    })
    // What came in the last seconds may not be read yet.
    expect(needing(host)).toBeGreaterThan(before + 35)
    expect((called(host, LIST).length - asked) / 3).toBeLessThan(8)
  })

  it('do not keep a button busy once the worker did what it asks', async () => {
    const w = world()
    const host = await on('root', {}, w)
    const { pass } = slow(w, 250)
    const from = big(60)
    let n = 0
    const flood = async (gone: number) => {
      if (gone % 200) return
      another(w, from, n, host.clock)
      await changedNow(host, `b${n++}`, 'status')
    }
    await host.press('silence:grp_smtp')
    void host.press('silence-some')
    await pass(host, 3 * SECOND, flood)
    expect(shown(host, 'done:grp_smtp')).toBe(true)
    expect(host.prop('undo:grp_smtp', 'loading')).toBeFalsy()
  })
})

const changedNow = (host: TestHost, id: string, op: string) =>
  host.emitObserved('sentinel::on-group-changed', {
    op,
    group_id: `grp_${id}`,
    status: 'new',
    occurrence_count: 1,
  } as never)

describe('an answer that comes after a newer one', () => {
  it('does not take its place, on the first page', async () => {
    const w = world()
    const host = await on('root', {}, w)
    // The first of the two readings is slow; what changed meanwhile is in the second.
    let release = () => {}
    let first = true
    w.hold = (fn) => {
      if (fn !== LIST || !first) return undefined
      return new Promise((go) => {
        const before = release
        release = () => {
          before()
          go()
        }
      })
    }
    await changed(host, 'smtp')
    first = false
    w.groups.smtp.row.status = 'resolved'
    w.groups.smtp.row.resolved_at_ms = NOW
    await changed(host, 'smtp')
    release()
    await host.tick(500)
    expect(shown(host, 'need:grp_smtp')).toBe(false)
  })

  it('does not take its place, on a page that asks about one', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_smtp' }, w)
    // Whoever asks before the change is read waits: the page, and what stands beside it.
    const held: (() => void)[] = []
    let first = true
    w.hold = (fn) =>
      fn === 'sentinel::groups::get' && first
        ? new Promise((go) => {
            held.push(go)
          })
        : undefined
    await changed(host, 'smtp')
    first = false
    expect(held.length).toBeGreaterThan(0)
    expect(shown(host, 'why')).toBe(false)
    const { CAUSES } = await import('./data')
    w.groups.smtp.row = { ...w.groups.smtp.row, status: 'diagnosed', has_diagnosis: true }
    w.causes.smtp = CAUSES.smtp
    await changed(host, 'smtp')
    expect(shown(host, 'why')).toBe(true)
    for (const release of held) release()
    await host.tick(500)
    expect(shown(host, 'why')).toBe(true)
  })

  it('is shown while no newer one is there: errors that keep coming do not hide it', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_smtp' }, w)
    const { pass } = slow(w, 2600)
    w.groups.smtp.message = () => 'other words now'
    await pass(host, 9 * SECOND, async (gone) => {
      if (gone % 500) return
      fails(host, w, 'smtp')
      await changedNow(host, 'smtp', 'occurrence')
    })
    expect(text(host)).toContain('other words now')
  })
})

describe('a worker that stops to answer', () => {
  const dead = (w: World) => {
    for (const fn of [LIST, 'sentinel::status', 'sentinel::groups::activity', 'sentinel::investigations::list'])
      w.broken[fn] = new HostError('function_not_found', 'no such function')
  }

  it('is noticed within a minute or so, with no event to say it', async () => {
    const w = world()
    const host = await on('root', {}, w)
    dead(w)
    await host.tick(2 * MINUTE)
    expect(text(host, 'notice')).toContain('Not reading since 14:2')
    expect(text(host, 'today')).not.toMatch(/still going/i)
  })

  it('is asked about once a minute, not more', async () => {
    const host = await on('root')
    const asked = called(host, 'sentinel::status').length
    await host.tick(10 * MINUTE)
    const more = called(host, 'sentinel::status').length - asked
    expect(more).toBeGreaterThanOrEqual(9)
    expect(more).toBeLessThanOrEqual(12)
  })

  it('that missed one question is not said to be gone', async () => {
    const w = world()
    const host = await on('root', {}, w)
    w.broken['sentinel::status'] = new HostError('timeout', 'no answer')
    await host.tick(MINUTE + SECOND)
    expect(shown(host, 'notice'), 'before it is asked again').toBe(false)
    w.broken = {}
    await host.tick(MINUTE)
    expect(shown(host, 'notice')).toBe(false)
  })

  it('and answers again is read again', async () => {
    const w = world()
    const host = await on('root', {}, w)
    dead(w)
    await host.tick(2 * MINUTE)
    w.broken = {}
    w.groups.smtp.row.status = 'resolved'
    await host.tick(2 * MINUTE)
    expect(shown(host, 'notice')).toBe(false)
    expect(shown(host, 'need:grp_smtp')).toBe(false)
  })

  it('is not watching on Home either', async () => {
    const w = world({ groups: {}, causes: {}, looks: [], moves: {} })
    const host = await home('need', 'S', {}, w)
    expect(read(host, 'widget-quiet')).toContain('Watching')
    dead(w)
    await host.tick(2 * MINUTE)
    expect(read(host, 'widget-quiet')).toContain('Not reading since 14:26')
  })
})

describe('a backlog that is read after a while', () => {
  it('counts each error where it happened, opens nothing that was closed, and ends', async () => {
    const w = world()
    const smtp = w.groups.smtp
    // Closed ten minutes ago; what failed before that is still being read.
    Object.assign(smtp.row, { status: 'resolved', resolved_at_ms: NOW - 10 * MINUTE })
    const behind = (left: number) => {
      w.status = { ...STATUS, ingest: { ...(STATUS.ingest as object), queued: left } }
    }
    behind(900)
    const host = await on('root', {}, w)
    const page = await on('problem', { id: 'grp_smtp' }, w)
    expect(read(host, 'notice')).toContain('900 still to read')
    const before = Number(smtp.row.occurrence_count)
    for (let left = 600; left >= 0; left -= 300) {
      behind(left)
      for (let n = 0; n < 5; n++) failedAt(w, 'smtp', NOW - (40 - n) * MINUTE)
      for (const h of [host, page]) {
        await changed(h, 'smtp')
        await h.tick(61 * SECOND)
      }
    }
    expect(smtp.row.occurrence_count).toBe(before + 15)
    expect(shown(host, 'notice')).toBe(false)
    expect(shown(host, 'need:grp_smtp')).toBe(false)
    expect(read(page, 'problem-hero')[0]).toBe('Closed')
    expect(text(page)).not.toContain('Came back')
  })
})

describe('what waits, and what was lost', () => {
  const says = (ingest: object) => {
    const w = world()
    w.status = { ...STATUS, ingest: { ...(STATUS.ingest as object), ...ingest } }
    return w
  }

  it('is said over the page while it is far behind', async () => {
    const host = await on('root', {}, says({ queued: 5_120 }))
    expect(read(host, 'notice')).toContain('5,120 still to read')
    const near = await on('root', {}, says({ queued: 3 }))
    expect(shown(near, 'notice')).toBe(false)
  })

  it('is said with what it watches, and nothing is known to be whole since', async () => {
    const lost = { lost_total: 3, lost_since_ms: NOW - 21 * MINUTE, lost_last_ms: NOW - 20 * MINUTE }
    const host = await on('quiet', {}, says(lost))
    expect(read(host, 'watching')).toEqual(['It is watching', '412 failures read since it started, 3 lost since 14:05'])
    const page = await on('root', {}, says(lost))
    expect(text(page, 'last-day')).toContain('Some errors were lost: there may be more than these.')
  })

  it('counts every way to lose one, also of a worker without the sum', async () => {
    for (const way of ['lost_before_capture', 'tick_backlog_dropped', 'dropped_failed']) {
      const host = await on('quiet', {}, says({ lost_total: undefined, [way]: 3 }))
      expect(read(host, 'watching')[1], way).toBe('412 failures read since it started, 3 lost')
    }
  })

  it('is not said to be none by a worker that does not count them', async () => {
    const host = await on('quiet', {}, says({ lost_total: undefined }))
    expect(read(host, 'watching')).toEqual(['It is watching', '412 failures read since it started'])
    await host.press('watching')
    expect(text(host, 'watched')).toContain('not counted')
  })

  it('is said when the queue does not take it', async () => {
    const host = await on('root', {}, says({ queue_down_since_ms: NOW - 21 * MINUTE, queued: 12 }))
    expect(read(host, 'notice')[0]).toBe('Not reading since 14:05')
    expect(text(host, 'notice')).toContain('12 still to read')
    expect(text(host, 'today')).not.toMatch(/still going/i)
  })
})
