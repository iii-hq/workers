import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { oncePerBrowser } from '@/lib/once-per-browser'
import { updateNoticeSettings } from './settings'
import {
  behind,
  both,
  change,
  closeBrowser,
  FakeNotification,
  harness,
  inFront,
  localStorage,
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

const other = { id: 'n-b', session_id: 'chat-b' }

describe('behind other toasts', () => {
  it('N16: the newer notice of a chat comes to the front, and is confirmed there', async () => {
    const window = await inFront()
    show(notice({ kind: 'failed' }))
    window.toasts()
    show(notice(other))
    window.toasts()
    const asked = notice()
    show(asked)
    expect(window.front()).toEqual(asked)
    expect(harness.shown.at(-1)).toBe(`n-a:${asked.revision}`)
  })

  it('N16: it is in front in the other window too, once the person goes there', async () => {
    const one = await inFront()
    const two = await behind()
    show(notice({ kind: 'failed' }))
    show(notice(other))
    const asked = notice()
    show(asked)
    one.toasts()
    two.focus()
    expect(two.front()).toEqual(asked)
  })

  it('N32: one behind another is not confirmed before it can be read', async () => {
    const window = await inFront()
    const covered = notice()
    const front = notice(other)
    show(covered)
    show(front)
    window.toasts()
    expect(harness.shown).toEqual([`n-b:${front.revision}`])
    window.notices.desk.dismiss(front)
    window.toasts()
    expect(harness.shown.at(-1)).toBe(`n-a:${covered.revision}`)
  })

  it('N32: covered while the person was away, it is not confirmed when they are back', async () => {
    updateNoticeSettings({ mode: 'sound' })
    const window = await behind()
    window.audible = false
    const covered = notice()
    show(covered)
    window.toasts()
    show(notice(other))
    window.toasts()
    window.focus()
    window.toasts()
    expect(harness.shown).not.toContain(`n-a:${covered.revision}`)
  })

  it('N32: asked again for one nobody could read, it comes to the front', async () => {
    const window = await inFront()
    const covered = notice()
    show(covered)
    show(notice(other))
    window.toasts()
    show(covered)
    expect(window.front()).toEqual(covered)
    expect(harness.shown).toContain(`n-a:${covered.revision}`)
  })

  it('N32: covered when the person goes to another app, it is still there', async () => {
    both()
    const window = await inFront()
    show(notice())
    show(notice(other))
    window.toasts()
    window.blur()
    await wait(0)
    expect(window.toasts()).toHaveLength(2)
  })
})

describe('reloads', () => {
  it('N18: two windows reload together: the system notice is up again, once', async () => {
    both()
    const one = await behind()
    const two = await behind()
    show(notice())
    await wait(0)
    one.reload()
    two.reload()
    expect(systemTitles()).toEqual([])
    await wait(5_000)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(FakeNotification.banners).toBe(2)
    expect(sounds(one, two)).toHaveLength(1)
  })

  it('N18: one of two reloads: the other does not put it up as well', async () => {
    both()
    const one = await behind()
    await behind()
    show(notice())
    await wait(0)
    one.reload()
    await wait(5_000)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(FakeNotification.made).toBe(2)
  })

  it('N18: what came while the connection was gone gets a system notice, but not "done"', async () => {
    both()
    const window = await behind()
    window.connection('reconnecting')
    harness.open = [notice(), notice({ ...other, kind: 'done' })]
    window.connection('connected')
    await wait(START_MS)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(harness.shown).toEqual([`n-a:${harness.open[0].revision}`])
    expect(sounds(window)).toEqual([])
  })

  it('N18: its newer notice, learned on a reconnect, is confirmed too', async () => {
    const window = await inFront()
    const failed = notice({ kind: 'failed' })
    show(failed)
    window.toasts()
    window.connection('reconnecting')
    const asked = notice()
    harness.open = [asked]
    window.connection('connected')
    await wait(START_MS)
    window.toasts()
    expect(harness.shown).toEqual([
      `n-a:${failed.revision}`,
      `n-a:${asked.revision}`,
    ])
  })
})

describe('one lock per event', () => {
  it('N14: a tab that waits for a click with another event holds nothing up', async () => {
    both()
    const window = await behind()
    void oncePerBrowser('a chat of the old bell', () => new Promise(() => {}))
    show(notice())
    await wait(0)
    expect(sounds(window)).toHaveLength(1)
    expect(systemTitles()).toHaveLength(1)
  })
})

describe('"Off" and back', () => {
  it('N28: what waits is there again', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    window.toasts()
    await wait(0)
    updateNoticeSettings({ mode: 'off' })
    expect(window.toasts()).toEqual([])
    await wait(START_MS)
    updateNoticeSettings({ mode: 'sound' })
    await wait(START_MS)
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toHaveLength(1)
  })

  it('N28: no window reads "Off" between two other choices', async () => {
    updateNoticeSettings({ mode: 'notifications' })
    const shown = await inFront()
    show(notice())
    const asked = shown.toasts()
    const { setItem } = localStorage
    // Another window hears of every key by itself, right after it is written.
    localStorage.setItem = (key, value) => {
      const entries = setItem(key, value)
      globalThis.window.dispatchEvent(
        Object.assign(new Event('storage'), { key }),
      )
      return entries
    }
    updateNoticeSettings({ mode: 'sound' })
    expect(shown.toasts()).toEqual(asked)
    updateNoticeSettings({ mode: 'notifications' })
    expect(shown.toasts()).toEqual(asked)
    localStorage.setItem = setItem
  })
})

describe('the system notice', () => {
  it('N22: names turned off: the name goes from it at once, silently', async () => {
    both()
    const window = await behind()
    window.names = { 'chat-a': 'Groceries' }
    show(notice())
    await wait(0)
    expect(FakeNotification.up[0].options.body).toBe('Groceries')
    window.names = {}
    updateNoticeSettings({ showNames: true })
    await wait(0)
    expect(FakeNotification.up).toHaveLength(1)
    expect(FakeNotification.up[0].options.body).toBeUndefined()
    expect(FakeNotification.banners).toBe(1)
    expect(sounds(window)).toHaveLength(1)
  })

  it('N32: a browser that refuses it has said so by its sound, and is not asked again', async () => {
    both()
    FakeNotification.broken = true
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(START_MS)
    expect(sounds(window)).toHaveLength(1)
    // Otherwise the next device rings as well.
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
    expect(harness.presents.at(-1)?.shows).toMatchObject({
      sound: true,
      system: false,
    })
    show(notice(other))
    await wait(START_MS)
    expect(FakeNotification.tried).toBe(1)
    expect(harness.shown).toHaveLength(2)
  })

  it('N15: a bundle that shrinks is one banner, not three', async () => {
    both()
    await behind()
    const four = notice({ kind: 'done', chats: ['a', 'b', 'c', 'd'] })
    show(four)
    await wait(0)
    for (const chats of [
      ['a', 'b', 'c'],
      ['a', 'b'],
    ]) {
      change({ ...four, revision: four.revision + 5 - chats.length, chats })
      await wait(0)
    }
    expect(systemTitles()).toEqual(['2 chats completed'])
    expect(FakeNotification.banners).toBe(1)
  })

  it('"done" that the person closed there is not told again as a toast', async () => {
    both()
    const window = await behind()
    show(notice({ kind: 'done' }))
    await wait(0)
    FakeNotification.up[0].close()
    window.focus()
    expect(window.toasts()).toEqual([])
  })

  it('"done" told by another window is no toast when the person is back in this one', async () => {
    both()
    await behind()
    const two = await behind()
    show(notice({ kind: 'done' }))
    await wait(0)
    two.focus()
    expect(two.toasts()).toEqual([])
  })

  it('N36: a question whose system notice was closed still waits in the console', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    FakeNotification.up[0].close()
    window.focus()
    expect(window.toasts()).toEqual([asked])
  })
})
