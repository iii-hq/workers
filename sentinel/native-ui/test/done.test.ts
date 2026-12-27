/** What the worker answers when there was nothing left to do is not a thing done here. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { HOUR } from '../src/model/time'
import { look, NOW } from './data'
import { called, changed, read, world } from './fake'
import { on, shown } from './kit'

/** Somebody else does it on another screen, and this one was not told yet. */
const meanwhile = (w: ReturnType<typeof world>, id: string, more: object) => Object.assign(w.groups[id].row, more)

describe('a decision that was taken already', () => {
  it('to silence is not said to be this one, and has no way back here', async () => {
    const w = world()
    const host = await on('root', {}, w)
    await host.press('silence:grp_smtp')
    meanwhile(w, 'smtp', { status: 'ignored', ignore_rule: { kind: 'forever' } })
    await host.press('silence-forever')
    expect(host.toasts.at(-1)?.text).toBe('It was silenced like that already')
    expect(shown(host, 'done:grp_smtp')).toBe(false)
    await changed(host, 'smtp')
    expect(shown(host, 'done:grp_smtp')).toBe(false)
  })

  it('to close counts only what this one closed', async () => {
    const w = world()
    const host = await on('root', {}, w)
    meanwhile(w, 'stock', { status: 'resolved', resolved_at_ms: NOW })
    await host.press('solved:grp_wh')
    await changed(host, 'wh')
    expect(read(host, 'done:grp_wh')).toContain('Closed, with the one that came with it')
    // Its undo leaves the other person's alone.
    await host.press('undo:grp_wh')
    expect(called(host, 'sentinel::groups::undo').map((c) => c.group_id)).toEqual(['grp_wh', 'grp_gave'])
  })

  it('to close all of them says so, and offers nothing to take back', async () => {
    const w = world()
    const host = await on('root', {}, w)
    for (const id of ['wh', 'stock', 'gave']) meanwhile(w, id, { status: 'resolved', resolved_at_ms: NOW })
    await host.press('solved:grp_wh')
    expect(host.toasts.at(-1)?.text).toBe('It was closed already')
    await changed(host, 'wh')
    expect(shown(host, 'done:grp_wh')).toBe(false)
  })

  it('that is not possible any more says why, and shows what is there', async () => {
    const w = world()
    const host = await on('root', {}, w)
    w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW, finished_ms: undefined }))
    meanwhile(w, 'smtp', { status: 'investigating' })
    await host.press('silence:grp_smtp')
    await host.press('silence-some')
    expect(host.toasts.at(-1)?.text).toBe('Couldn’t silence it: something else happened to it meanwhile')
    expect(shown(host, 'looking:grp_smtp')).toBe(true)
  })

  it('to hear one again that is heard already is not one of this screen', async () => {
    const w = world()
    const host = await on('quiet', {}, w)
    await host.press('silent:grp_addr')
    meanwhile(w, 'addr', { status: 'new', ignore_rule: undefined })
    await host.press('hear:grp_addr')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    expect(shown(host, 'silent:grp_addr')).toBe(false)
  })
})

describe('to close one with those that came with it', () => {
  /** Three of its errors a moment ago: it fails now. */
  const fails = (w: ReturnType<typeof world>, id: string) => {
    w.groups[id].times.push(NOW - 3000, NOW - 2000, NOW - 1000)
    w.groups[id].row.last_seen_ms = NOW - 1000
  }

  it('leaves the ones that still fail open, and says so', async () => {
    const w = world()
    fails(w, 'stock')
    const host = await on('root', {}, w)
    await host.press('solved:grp_wh')
    expect(called(host, 'sentinel::groups::resolve').map((c) => c.group_id)).toEqual(['grp_wh', 'grp_gave'])
    expect(host.toasts.at(-1)?.text).toBe('1 related is still failing')
    await changed(host, 'wh')
    expect(read(host, 'done:grp_wh')).toContain('Closed, with the one that came with it')
  })

  it('asks about those that would be closed, and not about those that fail', async () => {
    const w = world()
    fails(w, 'stock')
    const host = await on('problem', { id: 'grp_wh' }, w)
    await host.press('solved')
    expect(read(host, 'solved-sheet')).toContain('Close the one with the same cause too')
    await host.press('solved-act')
    expect(called(host, 'sentinel::groups::resolve').map((c) => c.group_id)).toEqual(['grp_wh', 'grp_gave'])
    expect(host.toasts.at(-1)?.text).toBe('1 related is still failing')
  })

  it('counts only those the worker closed', async () => {
    const w = world()
    const host = await on('root', {}, w)
    // An agent began on one of them, and this screen was not told yet.
    meanwhile(w, 'gave', { status: 'investigating' })
    await host.press('solved:grp_wh')
    expect(host.toasts.some((t) => t.text.startsWith('Couldn’t close “inventory.sync gave up'))).toBe(true)
    await changed(host, 'wh')
    expect(read(host, 'done:grp_wh')).toContain('Closed, with the one that came with it')
    await host.press('undo:grp_wh')
    expect(called(host, 'sentinel::groups::undo').map((c) => c.group_id)).toEqual(['grp_wh', 'grp_stock'])
  })
})

describe('one of those with the same cause that came back', () => {
  it('stays open, and is not said to fail while it is quiet', async () => {
    const w = world()
    meanwhile(w, 'stock', { status: 'regressed', resolved_at_ms: NOW - 2 * HOUR, regressed_at_ms: NOW - HOUR })
    const host = await on('problem', { id: 'grp_wh' }, w)
    await host.press('solved')
    await host.press('solved-act')
    expect(called(host, 'sentinel::groups::resolve').map((c) => c.group_id)).toEqual(['grp_wh', 'grp_gave'])
    expect(host.toasts.at(-1)?.text).toBe('1 related stays open: it came back')
  })
})

describe('to take one back', () => {
  it('that the worker refuses is not done, and the row stays', async () => {
    const w = world()
    const host = await on('root', {}, w)
    await host.press('solved:grp_wh')
    await changed(host, 'wh')
    // Something else happened to it since.
    w.before = {}
    await host.press('undo:grp_wh')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
    await host.tick(500)
    expect(w.groups.wh.row.status).toBe('resolved')
    expect(shown(host, 'done:grp_wh')).toBe(true)
  })
})

describe('an answer that is lost on the way', () => {
  it('is not a failure when the thing was done: it is shown, with its way back', async () => {
    const w = world({ lost: ['sentinel::groups::resolve'] })
    const host = await on('root', {}, w)
    await host.press('solved:grp_wh')
    await host.tick(500)
    expect(host.toasts.map((t) => t.text).join()).not.toContain('Couldn’t')
    expect(shown(host, 'done:grp_wh')).toBe(true)
    await host.press('undo:grp_wh')
    expect(w.groups.wh.row.status).toBe('diagnosed')
  })

  it('of an agent that started opens where it is seen working', async () => {
    const w = world({ lost: ['sentinel::investigate'] })
    const host = await on('root', {}, w)
    await host.press('find-out:grp_smtp')
    await host.tick(500)
    expect(host.toasts).toHaveLength(0)
    expect(shown(host, 'stop')).toBe(true)
  })

  it('says that it is not known, when nothing changed so far', async () => {
    const w = world()
    w.broken['sentinel::groups::resolve'] = new HostError('timeout', 'did not answer')
    const host = await on('root', {}, w)
    await host.press('solved:grp_wh')
    await host.tick(500)
    expect(host.toasts.at(-1)?.text).toBe('No answer in time: look here in a moment before you try again')
    expect(shown(host, 'need:grp_wh')).toBe(true)
  })
})

describe('an agent', () => {
  const working = () => {
    const w = world()
    w.groups.smtp.row.status = 'investigating'
    w.looks.unshift(look('smtp', { status: 'running', created_ms: NOW - 38_000, finished_ms: undefined }))
    return w
  }

  it('that ended before it was stopped was not stopped', async () => {
    const w = working()
    const host = await on('problem', { id: 'grp_smtp' }, w)
    Object.assign(w.looks[0], { status: 'completed', finished_ms: NOW, duration_ms: 38_000 })
    w.groups.smtp.row.status = 'new'
    await host.press('stop')
    expect(host.toasts.at(-1)?.text).toBe('It had ended already')
    expect(read(host).join('\n')).not.toContain('You stopped it')
  })

  it('that was looking already did not get what is written now', async () => {
    const w = world()
    const host = await on('problem', { id: 'grp_reset' }, w)
    await host.press('look-again')
    await host.type('again-hint', 'the disk was full')
    w.looks.unshift(look('reset', { id: 'inv_other', status: 'running', created_ms: NOW, finished_ms: undefined }))
    w.groups.reset.row.status = 'investigating'
    await host.press('again-act')
    expect(host.toasts.at(-1)?.text).toBe('An agent was looking into it already, and did not get what you wrote')
    expect(w.looks.filter((l) => l.status === 'running')).toHaveLength(1)
  })
})
