import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { IN_USE_MS } from './presence'
import { updateNoticeSettings } from './settings'
import {
  behind,
  both,
  change,
  closeBrowser,
  emit,
  FakeNotification,
  harness,
  inFront,
  notice,
  openBrowser,
  show,
  sounds,
  systemTitles,
  takeBack,
  wait,
} from './testing'

beforeEach(openBrowser)
afterEach(closeBrowser)

describe('where a notice shows', () => {
  it('N11: a toast and one sound in the window in front, no system notice', async () => {
    both()
    const window = await inFront('chat-b')
    const asked = notice()
    show(asked)
    expect(window.toasts()).toEqual([asked])
    await wait(0)
    expect(sounds(window)).toEqual(['completed'])
    expect(systemTitles()).toEqual([])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
  })

  it('N11: another device rings, so this one is silent and shows nothing', async () => {
    const window = await inFront()
    show(notice(), { ring: 'the laptop' })
    await wait(5_000)
    expect(window.toasts()).toEqual([])
    expect(sounds(window)).toEqual([])
    expect(harness.shown).toEqual([])
  })

  it('N12: with no window in front the system says it, once', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    expect(systemTitles()).toEqual(['A chat needs you'])
    expect(FakeNotification.up[0].options).toMatchObject({
      silent: true,
      requireInteraction: true,
    })
    expect(sounds(window)).toEqual(['completed'])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
  })

  it('N36: without a phone every open console shows it, silent but for one', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked, { ring: 'the laptop', show_on: 'all' })
    expect(window.toasts()).toEqual([asked])
    await wait(60_000)
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toEqual([])
  })

  it('off: a toast here, and neither a sound nor a notice of the system', async () => {
    both()
    const window = await behind()
    const asked = { ...notice(), quiet: true as const }
    show(asked, { ring: undefined, show_on: 'all' })
    await wait(0)
    expect(systemTitles()).toEqual([])
    expect(sounds(window)).toEqual([])
    expect(window.toasts()).toEqual([asked])
  })

  it('off after it rang: the notice of the system goes with it', async () => {
    both()
    await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    expect(systemTitles()).toHaveLength(1)
    const later = {
      ...asked,
      revision: asked.revision + 1,
      quiet: true as const,
    }
    show(later, { ring: undefined })
    await wait(0)
    expect(systemTitles()).toEqual([])
  })

  it('N10: the chat is on screen and in use: no toast, no sound', async () => {
    const window = await inFront('chat-a')
    const done = notice({ kind: 'done' })
    show(done)
    await wait(0)
    expect(window.toasts()).toEqual([])
    expect(sounds(window)).toEqual([])
    // Seen, and the harness knows.
    expect(harness.shown).toEqual([`n-a:${done.revision}`])
  })

  it('N10: a question in the chat on screen makes no sound either', async () => {
    const window = await inFront('chat-a')
    const asked = notice()
    show(asked)
    await wait(0)
    expect(sounds(window)).toEqual([])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
  })

  it('N10: on screen, but nobody has touched it for a minute: it rings, and no other device has to', async () => {
    const window = await inFront('chat-a')
    await wait(IN_USE_MS)
    const asked = notice()
    show(asked)
    expect(harness.shown).toEqual([])
    await wait(0)
    expect(sounds(window)).toEqual(['completed'])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
  })

  it('N36: what needs the person is back once they leave the chat unsettled', async () => {
    const window = await inFront('chat-a')
    const asked = notice()
    show(asked)
    expect(window.toasts()).toEqual([])
    window.show('chat-b')
    expect(window.toasts()).toEqual([asked])
    window.show('chat-a')
    expect(window.toasts()).toEqual([])
  })

  it('opens the chat: what it said is seen, and stays gone', async () => {
    const window = await inFront('chat-b')
    show(notice({ kind: 'done' }))
    expect(window.toasts()).toHaveLength(1)
    window.show('chat-a')
    window.show('chat-b')
    expect(window.toasts()).toEqual([])
  })

  it('N24: the settings over a chat do not count as seeing it', async () => {
    const window = await inFront('chat-a')
    window.covered = true
    window.notices.look()
    show(notice({ kind: 'done' }))
    expect(window.toasts()).toHaveLength(1)
  })
})

describe('replaced, taken back, repeated', () => {
  it('N16: a second event of the same chat takes the place of the first', async () => {
    both()
    const window = await inFront()
    show(notice({ kind: 'done' }))
    const newer = notice({ kind: 'failed' })
    show(newer)
    expect(window.toasts()).toEqual([newer])
    window.blur()
    await wait(0)
    show(notice())
    await wait(0)
    show(notice({ kind: 'limit' }))
    await wait(0)
    expect(systemTitles()).toEqual(['Usage limit reached'])
  })

  it('N16: an older one that comes late changes nothing', async () => {
    const window = await inFront()
    const older = notice()
    const newer = notice({ kind: 'failed' })
    show(newer)
    show(older)
    expect(window.toasts()).toEqual([newer])
  })

  it('N16: its next notice is for another device: the old one goes here', async () => {
    const window = await inFront()
    show(notice({ kind: 'done' }))
    show(notice(), { ring: 'the laptop' })
    expect(window.toasts()).toEqual([])
  })

  it('N15: one of a bundle was seen elsewhere: it changes in place, without a sound', async () => {
    both()
    const window = await inFront()
    const three = notice({ kind: 'done', chats: ['a', 'b', 'c'] })
    show(three)
    window.toasts()
    await wait(0)
    const two = { ...three, revision: three.revision + 1, chats: ['a', 'b'] }
    change(two)
    await wait(0)
    expect(window.toasts()).toEqual([two])
    expect(sounds(window)).toHaveLength(1)
    // Told again, the harness could take it for a new one nobody rang for.
    expect(harness.shown).toHaveLength(1)
  })

  it('N15: behind another app the system notice changes, still one', async () => {
    both()
    const window = await behind()
    const three = notice({ kind: 'done', chats: ['a', 'b', 'c'] })
    show(three)
    await wait(0)
    change({ ...three, revision: three.revision + 1, chats: ['a', 'b'] })
    await wait(0)
    expect(systemTitles()).toEqual(['2 chats completed'])
    expect(sounds(window)).toHaveLength(1)
  })

  it('N15: a change draws nothing where the notice was not', async () => {
    both()
    const window = await inFront()
    change(notice())
    expect(window.toasts()).toEqual([])
    window.blur()
    await wait(0)
    change(notice({ id: 'n-b' }))
    await wait(3_000)
    expect(window.toasts()).toEqual([])
    expect(FakeNotification.made).toBe(0)
  })

  it('N15: "done" goes on collecting: one line, and it sounds again', async () => {
    const window = await inFront()
    show(notice({ kind: 'done' }))
    await wait(0)
    const more = notice({ kind: 'done', chats: ['chat-a', 'chat-b'] })
    show(more)
    await wait(0)
    expect(window.toasts()).toEqual([more])
    expect(sounds(window)).toHaveLength(2)
  })

  it('N17: settled on another device: toast and system notice go', async () => {
    both()
    const window = await inFront()
    const asked = notice()
    show(asked)
    takeBack(asked)
    expect(window.toasts()).toEqual([])
    window.blur()
    await wait(0)
    const again = notice()
    show(again)
    await wait(0)
    expect(systemTitles()).toHaveLength(1)
    takeBack(again)
    expect(systemTitles()).toEqual([])
  })

  it('N17: taken back before it was drawn: nothing shows, nothing sounds', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    takeBack(asked)
    await wait(5_000)
    expect(FakeNotification.made).toBe(0)
    expect(sounds(window)).toEqual([])
    expect(harness.shown).toEqual([])
  })

  it('N17: the take-back comes first, the notice after it', async () => {
    const window = await inFront()
    const asked = notice()
    takeBack(asked)
    show(asked)
    change(asked)
    await wait(0)
    expect(window.toasts()).toEqual([])
    expect(sounds(window)).toEqual([])
    // The next question of that chat is a new one.
    show(notice())
    expect(window.toasts()).toHaveLength(1)
  })

  it('N18: the same event twice: one toast, one sound', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    show(asked)
    await wait(1_000)
    show(asked)
    await wait(1_000)
    expect(window.toasts()).toEqual([asked])
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toHaveLength(1)
    expect(new Set(harness.shown)).toEqual(new Set([`n-a:${asked.revision}`]))
  })

  it('N18: closed by the person, the same event does not bring it back', async () => {
    const window = await inFront()
    const asked = notice()
    show(asked)
    window.notices.desk.dismiss(asked)
    show(asked)
    window.reload()
    harness.open = [asked]
    await wait(1_000)
    expect(window.toasts()).toEqual([])
  })
})

describe('choices and permission', () => {
  it('N28: off: no toast, no sound, nothing confirmed', async () => {
    updateNoticeSettings({ mode: 'off' })
    const window = await inFront()
    show(notice())
    await wait(5_000)
    expect(window.toasts()).toEqual([])
    expect(sounds(window)).toEqual([])
    expect(harness.shown).toEqual([])
  })

  it('N28: who changes nothing hears the sound and gets no system notice', async () => {
    const window = await behind()
    show(notice({ kind: 'failed' }))
    await wait(0)
    expect(sounds(window)).toEqual(['failed'])
    expect(FakeNotification.made).toBe(0)
    expect(harness.shown).toHaveLength(1)
  })

  it('N28: notifications only: no sound', async () => {
    updateNoticeSettings({ mode: 'notifications' })
    const window = await behind()
    show(notice())
    await wait(0)
    expect(systemTitles()).toHaveLength(1)
    expect(sounds(window)).toEqual([])
  })

  it('N28: only when a chat needs me: "done" stays quiet, a failure does not', async () => {
    updateNoticeSettings({ onlyNeedsYou: true })
    const window = await inFront()
    show(notice({ kind: 'done' }))
    await wait(0)
    expect(window.toasts()).toEqual([])
    expect(sounds(window)).toEqual([])
    show(notice({ kind: 'failed' }))
    expect(window.toasts()).toHaveLength(1)
  })

  it('N27: the permission is taken away: the sound still works, nothing is made', async () => {
    both()
    const window = await behind()
    FakeNotification.permission = 'denied'
    const asked = notice()
    show(asked)
    await wait(0)
    expect(FakeNotification.made).toBe(0)
    expect(sounds(window)).toEqual(['completed'])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
  })

  it('N27: a browser without Notification still has the toast and the sound', async () => {
    both()
    vi.stubGlobal('Notification', undefined)
    const window = await inFront()
    show(notice())
    await wait(0)
    expect(window.toasts()).toHaveLength(1)
    expect(sounds(window)).toHaveLength(1)
    expect(harness.presents.at(-1)?.shows.system).toBe(false)
  })

  it('N32: a browser that refuses its own notice does not claim to have shown it', async () => {
    updateNoticeSettings({ mode: 'notifications' })
    FakeNotification.broken = true
    await behind()
    await behind()
    show(notice())
    await wait(5_000)
    // One refusal is the browser's answer, and it counts as said nowhere.
    expect(FakeNotification.tried).toBe(1)
    expect(harness.shown).toEqual([])
  })
})

describe('what it says, and the click', () => {
  it('N21, N22: no name unless the page has one to give', async () => {
    both()
    const window = await behind()
    show(notice())
    await wait(0)
    expect(FakeNotification.up[0].options.body).toBeUndefined()
    window.names = { 'chat-a': 'Groceries' }
    show(notice())
    await wait(0)
    expect(FakeNotification.up[0].options.body).toBe('Groceries')
    // Of everything it was sent, nothing else is in it.
    expect(JSON.stringify(FakeNotification.up[0].options)).not.toContain(
      'chat-a',
    )
  })

  it('N24: a click brings the window and the chat, and the notice is gone', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    FakeNotification.up[0].click()
    await wait(0)
    expect(window.focus).toHaveBeenCalled()
    expect(window.opened).toEqual([asked])
    expect(systemTitles()).toEqual([])
    expect(window.toasts()).toEqual([])
  })

  it('back at the console the system notice goes, the toast has it', async () => {
    both()
    const window = await behind()
    const asked = notice()
    show(asked)
    await wait(0)
    expect(window.toasts()).toEqual([])
    window.focus()
    expect(systemTitles()).toEqual([])
    expect(window.toasts()).toEqual([asked])
  })

  it('ignores an event for a kind it does not know', async () => {
    const { parseNoticeEvent } = await import('./harness')
    expect(
      parseNoticeEvent({ op: 'show', notice: { ...notice(), kind: 'new' } }),
    ).toBeNull()
    expect(parseNoticeEvent({ op: 'later', notice: notice() })).toBeNull()
    emit({ op: 'take-back', notice: notice() })
  })
})
