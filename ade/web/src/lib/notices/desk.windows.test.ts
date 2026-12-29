import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  behind,
  both,
  closeBrowser,
  FakeNotification,
  type FakeWindow,
  harness,
  harnessIsReady,
  inFront,
  notice,
  openBrowser,
  START_MS,
  show,
  sounds,
  systemTitles,
  wait,
} from './testing'

beforeEach(openBrowser)
afterEach(closeBrowser)

const ids = (window: FakeWindow) => window.toasts().map(({ id }) => id)

describe('one voice per browser', () => {
  it('N14: two windows, one toast in the one in front, one sound', async () => {
    both()
    const back = await behind()
    const front = await inFront()
    show(notice())
    await wait(5_000)
    expect(ids(front)).toEqual(['n-a'])
    expect(back.toasts()).toEqual([])
    expect(sounds(front, back)).toHaveLength(1)
    expect(FakeNotification.made).toBe(0)
    expect(harness.shown).toHaveLength(1)
  })

  it('N14: two windows behind another app, one system notice, one sound', async () => {
    both()
    const windows = [await behind(), await behind()]
    show(notice())
    await wait(5_000)
    expect(FakeNotification.made).toBe(1)
    expect(sounds(...windows)).toHaveLength(1)
    expect(harness.shown).toHaveLength(1)
  })

  it('N14: a window nobody has clicked in leaves the sound to the other', async () => {
    const mute = await behind()
    mute.audible = false
    const other = await behind()
    show(notice())
    await wait(0)
    expect(sounds(mute, other)).toEqual(['completed'])
  })

  it('N14: the toast moves with the person to the other window', async () => {
    const one = await inFront()
    const two = await behind()
    show(notice())
    expect(ids(one)).toEqual(['n-a'])
    two.focus()
    await wait(0)
    expect(one.toasts()).toEqual([])
    expect(ids(two)).toEqual(['n-a'])
  })

  it('N14: closed while it speaks, the other window goes on, without a second sound', async () => {
    both()
    const one = await inFront()
    const two = await behind()
    show(notice())
    await wait(0)
    expect(sounds(one, two)).toHaveLength(1)
    one.close()
    await wait(3_000)
    // Nobody is in front any more, so the system has to say it.
    expect(systemTitles()).toEqual(['A chat needs you'])
    two.focus()
    expect(ids(two)).toEqual(['n-a'])
    expect(systemTitles()).toEqual([])
    expect(sounds(one, two)).toHaveLength(1)
  })

  it('N14: closed with its system notice up, the other window puts it up again', async () => {
    both()
    const one = await behind()
    const two = await behind()
    show(notice())
    await wait(0)
    expect(FakeNotification.made).toBe(1)
    one.close()
    await wait(3_000)
    expect(systemTitles()).toEqual(['A chat needs you'])
    FakeNotification.up[0].click()
    expect(two.opened).toHaveLength(1)
  })

  it('N14: a window that has gone says nothing afterwards', async () => {
    both()
    const one = await behind()
    const two = await behind()
    show(notice())
    await wait(0)
    one.close()
    await wait(100)
    two.close()
    await wait(5_000)
    expect(systemTitles()).toEqual([])
    expect(two.toasts()).toEqual([])
  })

  it('N32: the window in front has crashed: another one says it', async () => {
    both()
    const front = await inFront()
    const back = await behind()
    front.crash()
    show(notice())
    await wait(2_000)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(harness.shown).toHaveLength(1)
    expect(sounds(back)).toEqual(['completed'])
  })

  it('N14: the window in front hears it late: no system notice over it', async () => {
    both()
    const front = await inFront()
    await behind()
    const asked = notice()
    const { hear } = front
    front.hear = () => {}
    show(asked)
    await wait(3_000)
    expect(FakeNotification.made).toBe(0)
    hear({ op: 'show', notice: asked, show_on: 'all' })
    expect(front.toasts()).toEqual([asked])
  })

  it('N14: the window behind hears it last: nothing is said twice', async () => {
    both()
    const front = await inFront()
    const back = await behind()
    const done = notice({ kind: 'done' })
    const { hear } = back
    back.hear = () => {}
    show(done)
    front.toasts()
    await wait(100)
    front.notices.desk.dismiss(done)
    await wait(100)
    hear({ op: 'show', notice: done, ring: harness.presents[0].device_id })
    await wait(3_000)
    expect(back.toasts()).toEqual([])
    expect(FakeNotification.made).toBe(0)
    expect(sounds(front, back)).toHaveLength(1)
  })
})

describe('away and back', () => {
  it('N18: a reload with notices open: they are back, without a sound', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    await wait(0)
    harness.open = [asked]
    window.reload()
    await wait(START_MS)
    show(asked)
    await wait(0)
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toHaveLength(1)
  })

  it('N18: the page behind another app reloads: the system notice is up again', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    harness.open = [asked]
    window.reload()
    expect(systemTitles()).toEqual([])
    await wait(START_MS)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(sounds(window)).toHaveLength(1)
  })

  it('N18: the connection was gone: what was settled meanwhile goes, what came is there', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    await wait(0)
    window.connection('reconnecting')
    const failed = notice({ id: 'n-b', session_id: 'chat-b', kind: 'failed' })
    harness.open = [failed]
    window.connection('connected')
    await wait(START_MS)
    expect(window.toasts()).toEqual([failed])
    expect(sounds(window)).toHaveLength(1)
  })

  it('N36: a second window learns what is open too, and has it once it is in front', async () => {
    const one = await inFront()
    const asked = notice()
    show(asked)
    const two = await behind()
    await wait(1_000)
    expect(two.toasts()).toEqual([])
    two.focus()
    await wait(0)
    expect(two.toasts()).toEqual([asked])
    expect(sounds(one, two)).toHaveLength(1)
  })

  it('N20: "done" from before is not repeated here; what waits is there', async () => {
    const asked = notice({ id: 'n-b', session_id: 'chat-b' })
    harness.open = [notice({ kind: 'done' }), asked]
    const window = await inFront()
    expect(window.toasts()).toEqual([asked])
    // Nobody could be told of it: then the harness rings it, one line for all.
    const night = notice({ kind: 'done', chats: ['a', 'b', 'c'] })
    show(night)
    expect(window.toasts()).toEqual([asked, night])
  })

  it('N18: "done" that was up when the page reloaded is up again', async () => {
    const window = await inFront()
    const done = notice({ kind: 'done' })
    show(done)
    window.toasts()
    window.reload()
    await wait(START_MS)
    expect(window.toasts()).toEqual([done])
  })

  it('N18: the harness started again: what it settled meanwhile goes', async () => {
    const window = await inFront()
    show(notice())
    harness.open = []
    harnessIsReady()
    await wait(START_MS)
    expect(window.toasts()).toEqual([])
  })

  it('N32: while the harness is starting, "shown" is said again until it is heard', async () => {
    const window = await inFront()
    harness.starting = true
    show(notice())
    window.toasts()
    await wait(3_000)
    expect(harness.shown).toEqual([])
    harness.starting = false
    await wait(3_000)
    expect(harness.shown).toHaveLength(1)
  })

  it('N18: an answer older than the notice does not take it away', async () => {
    const window = await inFront()
    const asked = notice()
    const mark = window.notices.desk.mark()
    show(asked)
    window.notices.desk.reconcile([], mark, false)
    expect(window.toasts()).toEqual([asked])
    const newer = { ...asked, revision: asked.revision + 1 }
    window.notices.desk.reconcile([newer], window.notices.desk.mark(), false)
    expect(window.toasts()).toEqual([newer])
    window.notices.desk.reconcile([], window.notices.desk.mark(), false)
    expect(window.toasts()).toEqual([])
  })

  it('N11: a beat does not bring what another device shows', async () => {
    const window = await inFront()
    harness.open.push(notice())
    await wait(40_000)
    expect(harness.presents.length).toBeGreaterThan(1)
    expect(window.toasts()).toEqual([])
  })
})
