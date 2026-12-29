import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { updateNoticeSettings } from './settings'
import {
  closeBrowser,
  FakeNotification,
  FakeWindow,
  harness,
  harnessIsReady,
  notice,
  openBrowser,
  show,
  wait,
} from './testing'

beforeEach(openBrowser)
afterEach(closeBrowser)

const last = () => harness.presents.at(-1)
const count = () => harness.presents.length

async function used(...chats: string[]) {
  const window = new FakeWindow()
  window.chats = chats
  window.focus()
  window.touch()
  await wait(1_000)
  return window
}

describe('presence', () => {
  it('N10: says when it starts, with the chat in front and how long ago it was used', async () => {
    await used('chat-a')
    expect(last()).toMatchObject({
      chats: ['chat-a'],
      shows: { sound: true, system: false, only_needs_you: false },
    })
    expect(last()?.used_at_ms_ago).toBeLessThan(1_000)
  })

  it('N12: opened and never touched: it does not claim to have been used', async () => {
    new FakeWindow()
    await wait(1_000)
    expect(last()).not.toHaveProperty('used_at_ms_ago')
  })

  it('N10: another chat in front is told at once', async () => {
    const window = await used('chat-a')
    window.show('chat-b')
    await wait(300)
    expect(last()?.chats).toEqual(['chat-b'])
  })

  it('N33: in front for hours and nobody there: not in use after a minute', async () => {
    const window = await used('chat-a')
    await wait(10_000)
    window.touch()
    await wait(60_500)
    // Between two beats, so it was told because it changed.
    expect(last()?.used_at_ms_ago).toBeGreaterThanOrEqual(60_000)
    const before = count()
    await wait(3_600_000)
    expect(count()).toBe(before)
  })

  it('N12: behind another app it says so at once: no chat is in front', async () => {
    const window = await used('chat-a')
    window.blur()
    await wait(300)
    expect(last()?.chats).toEqual([])
  })

  it('N10: in use, it is heard of every half minute', async () => {
    const window = await used('chat-a')
    const before = count()
    for (let i = 0; i < 10; i += 1) {
      await wait(30_000)
      window.touch()
    }
    expect(count() - before).toBe(10)
  })

  it('N35: the harness started again: an idle console says that it is there too', async () => {
    new FakeWindow()
    await wait(600_000)
    const before = count()
    harnessIsReady()
    await wait(300)
    expect(count()).toBe(before + 1)
  })

  it('N18: while the harness is starting it asks again', async () => {
    harness.starting = true
    await used()
    expect(count()).toBe(0)
    harness.starting = false
    await wait(2_000)
    expect(count()).toBe(1)
  })

  it('N13: a notice the person closed is told at once, not with the next beat', async () => {
    const window = await used()
    const asked = notice()
    show(asked)
    window.toasts()
    const before = count()
    window.touch()
    window.notices.desk.dismiss(asked)
    await wait(300)
    expect(count()).toBe(before + 1)
  })

  it('N14: three windows are one device with one beat', async () => {
    new FakeWindow()
    new FakeWindow()
    await used('chat-a')
    const before = count()
    await wait(300_000)
    // A beat, and the one that says it is no longer in use.
    expect(count() - before).toBe(2)
    expect(new Set(harness.presents.map((p) => p.device_id)).size).toBe(1)
  })

  it('N14: from one window to the other it stays in use', async () => {
    const one = await used('chat-a')
    const two = await used('chat-b')
    const before = count()
    one.focus()
    await wait(1_000)
    expect(count()).toBe(before + 1)
    expect(last()?.chats).toEqual(['chat-a'])
    expect(last()?.used_at_ms_ago).toBeLessThan(5_000)
    two.close()
  })

  it('N35: the last window says goodbye, not the one before it', async () => {
    const one = await used('chat-a')
    const two = await used('chat-b')
    two.close()
    await wait(300)
    expect(harness.presents.some((p) => p.gone)).toBe(false)
    expect(last()?.chats).toEqual([])
    one.close()
    expect(last()).toMatchObject({ gone: true, chats: [] })
  })

  it('N32: the window that spoke has crashed: another one goes on', async () => {
    const front = await used('chat-a')
    new FakeWindow()
    await wait(1_000)
    front.crash()
    await wait(50_000)
    // Nobody has that chat in front any more.
    expect(last()?.chats).toEqual([])
  })

  it('N27: a permission or a choice that changes is told', async () => {
    await used()
    updateNoticeSettings({ mode: 'notifications' })
    await wait(300)
    expect(last()?.shows).toEqual({
      sound: false,
      system: true,
      only_needs_you: false,
    })
    FakeNotification.permission = 'denied'
    window.dispatchEvent(new Event('focus'))
    await wait(300)
    expect(last()?.shows.system).toBe(false)
  })

  it('N10: one that got no answer is said again, as things are by then', async () => {
    const window = await used('chat-a')
    harness.failing = 1
    window.show('chat-b')
    await wait(300)
    expect(last()?.chats).toEqual(['chat-a'])
    await wait(2_000)
    expect(last()?.chats).toEqual(['chat-b'])
  })

  it('N28: "Off" gets through from an idle console, however often it fails first', async () => {
    new FakeWindow()
    await wait(600_000)
    harness.failing = 4
    updateNoticeSettings({ mode: 'off' })
    await wait(60_000)
    expect(last()?.shows.sound).toBe(false)
  })

  it('N10: the retries grow apart, and end with an answer', async () => {
    await used('chat-a')
    harness.failing = 1_000
    updateNoticeSettings({ onlyNeedsYou: true })
    await wait(600_000)
    const tries = 1_000 - harness.failing
    expect(tries).toBeGreaterThan(5)
    expect(tries).toBeLessThan(30)
    harness.failing = 0
    await wait(60_000)
    const before = count()
    await wait(600_000)
    expect(count()).toBe(before)
  })

  it('N10: its answer was lost, and another window is in front by then: that one says it', async () => {
    const one = await used('chat-a')
    const two = new FakeWindow()
    two.chats = ['chat-a']
    await wait(1_000)
    harness.lostAfterMs = 1_000
    one.show('chat-c')
    await wait(300)
    expect(last()?.chats).toEqual(['chat-c'])
    // The same as was said before that, so nothing seems to have changed.
    two.focus()
    await wait(3_000)
    expect(last()?.chats).toEqual(['chat-a'])
  })

  it('N10: the window that got no answer is no longer in front: the other one says it', async () => {
    const one = await used('chat-a')
    const two = await used('chat-b')
    one.focus()
    await wait(300)
    harness.failing = 1
    one.show('chat-c')
    await wait(300)
    two.focus()
    await wait(3_000)
    expect(last()?.chats).toEqual(['chat-b'])
  })

  it('N18: two windows without an answer do not set each other off', async () => {
    harness.failing = 1_000
    new FakeWindow()
    new FakeWindow()
    await wait(60_000)
    expect(1_000 - harness.failing).toBeLessThan(20)
    harness.failing = 0
    await wait(60_000)
    expect(count()).toBeGreaterThan(0)
  })

  it('N18: without an answer at the start it asks again', async () => {
    harness.down = true
    await used()
    expect(count()).toBe(0)
    harness.down = false
    await wait(5_000)
    expect(count()).toBe(1)
  })
})
