import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Notice, NoticeEvent, Told } from './harness'
import { noticeDeviceId, updateNoticeSettings } from './settings'
import {
  behind,
  both,
  closeBrowser,
  FakeNotification,
  harness,
  inFront,
  notice,
  openBrowser,
  show,
  sounds,
  systemTitles,
  wait,
} from './testing'
import { noticeTitle, systemWords, toastWords } from './words'
import { parseNotification, parseNotificationEvent, withWorker } from './worker'

const sent = {
  id: 'x',
  title: 'The build failed',
  text: 'Two tests',
  session_id: 'chat-a',
  by_agent: true,
  topic: 'build-red',
  urgency: 'normal',
  revision: 5,
  news: 4,
  at_ms: 1,
}
const told = (patch: Partial<Told> = {}): Partial<Notice> => ({
  kind: 'told',
  told: { title: 'The build failed', urgent: false, byAgent: true, ...patch },
})

describe('what the worker sends', () => {
  it('becomes a notice with its words', () => {
    expect(parseNotification(sent)).toEqual({
      id: 'told:x',
      session_id: 'chat-a',
      kind: 'told',
      revision: 5,
      news: 4,
      told: {
        title: 'The build failed',
        text: 'Two tests',
        urgent: false,
        byAgent: true,
      },
    })
    expect(parseNotification({ ...sent, title: '' })).toBeNull()
    expect(parseNotification({ ...sent, revision: 'new' })).toBeNull()
  })

  it.each([
    'javascript:alert(1)',
    'http://iii.dev/',
    'https://me:secret@iii.dev/',
    'nothing',
  ])('drops the link %s', (link) => {
    expect(parseNotification({ ...sent, link })?.told?.link).toBeUndefined()
  })

  it('is shown on the one that rings, on all, or taken back', () => {
    expect(
      parseNotificationEvent({ op: 'show', notification: sent, ring: 'mac' }),
    ).toMatchObject({ op: 'show', ring: 'mac', notice: { id: 'told:x' } })
    expect(
      parseNotificationEvent({ op: 'show', notification: sent, all: true }),
    ).toMatchObject({ show_on: 'all' })
    expect(
      parseNotificationEvent({ op: 'take-back', id: 'x', revision: 9 }),
    ).toMatchObject({ op: 'take-back', notice: { id: 'told:x', revision: 9 } })
    expect(parseNotificationEvent({ op: 'dance' })).toBeNull()
  })
})

describe('its words', () => {
  const from = (byAgent: boolean): Notice =>
    ({ ...notice(), ...told({ byAgent, text: 'Two tests' }) }) as Notice

  it('are in the toast, with where they come from', () => {
    expect(toastWords(from(true), 'Release')).toEqual({
      title: 'The build failed',
      description: 'Two tests',
      from: 'From the chat “Release”',
    })
    expect(toastWords(from(true), undefined).from).toBe('From a chat')
    expect(toastWords(from(false), undefined).from).toBe('From a program')
    // Nobody checked that.
    expect(toastWords(from(false), 'Release').from).toBe(
      'Says it’s from the chat “Release”',
    )
    expect(toastWords(from(true), 'iii').from).toBe('From the chat “iii”')
    // The list has no name for it.
    expect(toastWords(from(true), '').from).toBe('From a chat')
    expect(toastWords(from(false), '').from).toBe('From a program')
  })

  it('are in no title of the system, which a locked screen shows', () => {
    expect(noticeTitle(from(true))).toBe('A chat has something for you')
    expect(noticeTitle(from(false))).toBe('iii has something for you')
    const names = { showNames: true, showWords: false }
    // Names were chosen, and nobody chose these words.
    expect(systemWords(from(true), 'Release', names)).toBeUndefined()
    expect(
      systemWords(from(true), 'Release', { ...names, showWords: true }),
    ).toBe('The build failed')
  })

  it('name a chat as a chat, where the system may show names', () => {
    const names = { showNames: true, showWords: false }
    expect(systemWords(notice(), 'iii', names)).toBe('The chat “iii”')
    expect(systemWords(notice(), undefined, names)).toBeUndefined()
    const none = { ...names, showNames: false }
    expect(systemWords(notice(), 'iii', none)).toBeUndefined()
  })
})

describe('on the desk', () => {
  beforeEach(openBrowser)
  afterEach(closeBrowser)

  it('shows and rings although its chat is on screen', async () => {
    const window = await inFront('chat-a')
    const asked = notice(told())
    show(asked)
    await wait(0)
    expect(window.toasts()).toEqual([asked])
    expect(sounds(window)).toEqual(['completed'])
    expect(harness.shown).toEqual([`n-a:${asked.revision}`])
  })

  it('says nothing of it on a locked screen', async () => {
    both()
    await behind()
    show(notice(told()))
    await wait(0)
    expect(systemTitles()).toEqual(['A chat has something for you'])
  })

  it('still shows it in words when the person comes back', async () => {
    both()
    const window = await behind()
    const asked = notice(told())
    show(asked)
    await wait(0)
    window.focus()
    window.touch()
    await wait(300)
    expect(window.toasts()).toEqual([asked])
  })

  it('keeps its words up after a click on the system’s notice', async () => {
    both()
    const window = await behind()
    const asked = notice(told())
    show(asked)
    await wait(0)
    FakeNotification.up[0].click()
    await wait(300)
    expect(window.opened).toEqual([asked])
    expect(window.toasts()).toEqual([asked])
  })

  it('is there after a reload, though it was announced before', async () => {
    const window = await inFront()
    const asked = notice(told())
    harness.open = [asked]
    window.reload()
    await wait(300)
    expect(window.toasts()).toEqual([asked])
  })

  it('comes through "Only when a chat needs me"', async () => {
    const window = await inFront()
    updateNoticeSettings({ onlyNeedsYou: true })
    show(notice(told()), { ring: noticeDeviceId() })
    expect(window.toasts()).toHaveLength(1)
  })
})

describe('the harness and the worker as one', () => {
  type Heard = (event: NoticeEvent) => void
  const source = (open: Notice[]) => {
    const hears = new Set<Heard>()
    return {
      present: vi.fn(async () => open),
      shown: vi.fn(async () => {}),
      closed: vi.fn(async () => {}),
      onChanged: vi.fn((listener: Heard) => {
        hears.add(listener)
        return () => {
          hears.delete(listener)
        }
      }),
      onReady: vi.fn((_: () => void) => () => {}),
      onConnection: vi.fn(() => () => {}),
      say: (event: NoticeEvent) => {
        for (const hear of hears) hear(event)
      },
    }
  }
  const presence = {
    device_id: 'mac',
    chats: [],
    shows: { sound: true, system: false, only_needs_you: false },
  }
  const mine = parseNotification(sent) as Notice
  const theirs = { ...mine, id: 'n1', kind: 'done' as const }
  const yes = () => true
  const away = () => new Error('timed out')
  const removed = () =>
    Object.assign(new Error('gone'), { code: 'function_not_found' })

  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('answers both lists, and each hears of its own', async () => {
    const [chats, worker] = [source([theirs]), source([mine])]
    const one = withWorker(chats, worker, yes)
    expect(await one.present(presence)).toEqual([theirs, mine])
    await one.shown('mac', mine)
    await one.closed?.(mine)
    await one.shown('mac', theirs)
    expect(worker.shown).toHaveBeenCalledTimes(1)
    expect(worker.closed).toHaveBeenCalledTimes(1)
    expect(chats.shown).toHaveBeenCalledExactlyOnceWith('mac', theirs)
  })

  it('keeps what is up while the worker is away, and asks again by itself', async () => {
    const [chats, worker] = [source([theirs]), source([mine])]
    const one = withWorker(chats, worker, yes)
    const again = vi.fn()
    const off = one.onReady(again)
    await one.present(presence)
    worker.present.mockRejectedValueOnce(away())
    expect(await one.present(presence)).toEqual([theirs, mine])
    await vi.advanceTimersByTimeAsync(5_000)
    expect(again).toHaveBeenCalledTimes(1)
    // One that restarts has no functions for a moment.
    worker.present.mockRejectedValueOnce(removed())
    expect(await one.present(presence)).toEqual([theirs, mine])
    off()
  })

  it('forgets what was closed or taken back in between', async () => {
    const [chats, worker] = [source([]), source([mine])]
    const one = withWorker(chats, worker, yes)
    const heard = vi.fn()
    one.onChanged(heard)
    await one.present(presence)
    worker.say({ op: 'take-back', notice: { ...mine, revision: 9 } })
    worker.present.mockRejectedValue(removed())
    expect(await one.present(presence)).toEqual([])
    worker.say({ op: 'show', notice: mine, ring: 'mac' })
    expect(await one.present(presence)).toEqual([mine])
    await one.closed?.(mine)
    expect(await one.present(presence)).toEqual([])
    expect(heard).toHaveBeenCalledTimes(2)
  })

  it('does not ask an engine that has no worker', async () => {
    const [chats, worker] = [source([theirs]), source([mine])]
    const one = withWorker(chats, worker, () => false)
    expect(await one.present(presence)).toEqual([theirs])
    expect(worker.present).not.toHaveBeenCalled()
  })

  it('fails with the harness, which asks for another try', async () => {
    const [chats, worker] = [source([]), source([mine])]
    chats.present.mockRejectedValueOnce(away())
    const one = withWorker(chats, worker, yes)
    await expect(one.present(presence)).rejects.toThrow('timed out')
    worker.present.mockRejectedValueOnce(away())
    await expect(
      withWorker(null, worker, yes).present(presence),
    ).rejects.toThrow('timed out')
  })

  it('leaves the bell to the harness', () => {
    const worker = source([])
    expect(withWorker(null, worker, yes).leavesTheBell).toBe(true)
    expect(withWorker(source([]), worker, yes).leavesTheBell).toBeUndefined()
  })
})
