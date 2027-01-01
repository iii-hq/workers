/**
 * New messages while the person looks elsewhere: a card over the console, and a notification of the computer when
 * this browser is not in front.
 */

import { type Host, IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { LaterItem, Message } from './api'
import { type ChatModel, type News, type State, waitingFor } from './model'
import { ring } from './sound'
import { laterWords, wordsOf } from './telling'

export const PAGE_ID = 'chat-client'
const STAYS = 8_000
const PLACED_EVERY = 250
const MOST = 3
const DISMISSED = 'chat-client:notify-dismissed'

/* asking for the computer's notifications */

export type NotifyState = 'on' | 'off' | 'ask' | 'dismissed' | 'none'

const listeners = new Set<() => void>()
const changed = () => {
  for (const listener of listeners) listener()
}
const supported = () => typeof Notification !== 'undefined' && window.isSecureContext

function notifyState(): NotifyState {
  if (!supported()) return 'none'
  if (Notification.permission === 'granted') return 'on'
  if (Notification.permission === 'denied') return 'off'
  try {
    return localStorage.getItem(DISMISSED) ? 'dismissed' : 'ask'
  } catch {
    return 'ask'
  }
}

export const useNotifyState = () =>
  useSyncExternalStore((listener) => {
    listeners.add(listener)
    return () => listeners.delete(listener)
  }, notifyState)

export const canAskToNotify = (state: NotifyState) => state === 'ask'

export async function askToNotify(): Promise<void> {
  if (supported()) await Notification.requestPermission()
  changed()
}

export function dismissNotifyHint(): void {
  try {
    localStorage.setItem(DISMISSED, '1')
  } catch {
    // It asks again next time.
  }
  changed()
}

/* showing them */

interface Notice {
  key: string
  headline: string
  words: string
  /** What the page opens on. */
  context: { conversation?: string; message?: string; thread?: string | null; machines?: boolean; view?: string }
  /** Read meanwhile, here or on another machine: no news any more. */
  over(state: State): boolean
  /** It stays until the person did something about it. */
  stays: boolean
}

function words(message: Message, people: State['people']): string {
  const text = message.text.trim() ? wordsOf({ text: message.text, files: [] }, people) : ''
  if (text) return text.length > 160 ? `${text.slice(0, 160)}…` : text
  const [file, ...more] = message.files
  return file ? `Sent ${file.name}${more.length ? ` and ${more.length} more` : ''}` : 'Sent a message'
}

function noticeOf(event: News, people: State['people']): Notice {
  if (event.type === 'machine') {
    const { name, waiting } = event
    return {
      key: `machine ${name} ${waiting}`,
      headline: waiting ? `“${name}” asks to open your chat` : `“${name}” came into your chat`,
      words: waiting ? 'Let it in only if it is yours.' : 'It reads and writes as you. If it is not yours, remove it.',
      context: { machines: true },
      over: (state) => (waiting ? !state.waiting.some((a) => a.name === name) : !state.machines.some((m) => m.new)),
      stays: true,
    }
  }
  if (event.type === 'reminded') return reminderOf(event.item, people)
  const { conversation, title, message } = event
  const who = message.person.display_name
  return {
    key: message.id,
    // `#general` and who wrote, or only who wrote when the conversation is with them.
    headline: title === who ? title : `${who} in ${title}`,
    words: words(message, people),
    context: { conversation, message: message.id, thread: message.thread },
    over: (state) => {
      if (message.thread) return state.mine.find((t) => t.message.id === message.thread)?.message.replies?.unread === 0
      const c = state.conversations?.find((x) => x.id === conversation)
      return !!c && c.seen >= message.seq
    },
    stays: false,
  }
}

const reminderKey = (id: string) => `remind:${id}`

function reminderOf(item: LaterItem, people: State['people']): Notice {
  const { id, message, conversation, person, title, kind, text } = item
  const where =
    person && title ? `${person.display_name} ${kind === 'direct' ? 'in a direct message' : `in ${title}`}` : ''
  return {
    key: reminderKey(id),
    headline: where ? `Reminder: ${where}` : 'Reminder',
    words: message ? words(message, people) : laterWords(item, people),
    context:
      message && conversation ? { conversation, message: message.id, thread: message.thread } : { view: 'later' },
    // Done or set to another time meanwhile: see `onPersonal` below.
    over: () => false,
    stays: false,
  }
}

/** Under the title and the bookmarks of a chat that is on screen: a notice hides neither its name nor its buttons. */
function below(): number {
  const bars = [...document.querySelectorAll('.tc-page .tc-head, .tc-page .tc-marks')].map(
    (bar) => bar.getBoundingClientRect().bottom,
  )
  return Math.max(56, ...bars.map((bottom) => Math.min(bottom, window.innerHeight / 3) + 8))
}

/** How many wait, in front of whatever the console calls this tab. */
function countInTitle(count: number): void {
  const name = document.title.replace(/^\(\d+\+?\) /, '')
  const title = count > 0 ? `(${count > 99 ? '99+' : count}) ${name}` : name
  if (title !== document.title) document.title = title
}

export function createNotices(host: Host, model: ChatModel) {
  const open = (n: Notice) => host.panels?.open({ pageId: PAGE_ID, context: n.context })

  return function Notices() {
    const [notices, setNotices] = useState<Notice[]>([])
    const timers = useRef(new Map<string, ReturnType<typeof setTimeout>>())
    // The notices keep the chat's one observer alive while no page of it is open.
    const state = useSyncExternalStore(model.subscribe, () => model.state)
    const [top, setTop] = useState(56)
    const count = waitingFor(state)
    useEffect(() => countInTitle(count), [count])
    useEffect(() => () => countInTitle(0), [])

    useEffect(() => {
      const gone = timers.current
      const off = model.onNews((event) => {
        if (event.type === 'arrived' && model.isWatched(event.message.thread ?? event.conversation)) return
        // The list beside them says it already, and a card would cover what they read.
        if (event.type === 'arrived' && document.hasFocus() && document.querySelector('.tc-page .tc-nav')) return
        if (event.type === 'machine' && model.isWatched('machines')) return
        const n = noticeOf(event, model.state.people)
        if (event.type !== 'machine' && event.sound) void ring()
        if (!document.hasFocus() && notifyState() === 'on') {
          // The same `tag` from every open tab is one notification.
          const shown = new Notification(n.headline, { body: n.words, tag: n.key })
          shown.onclick = () => {
            window.focus()
            open(n)
            shown.close()
          }
        }
        setNotices((all) => [...all.filter((x) => x.key !== n.key), n].slice(-MOST))
        if (n.stays) return
        const leave = () => {
          // Nobody saw it yet: it waits for them.
          if (!document.hasFocus()) {
            gone.set(n.key, setTimeout(leave, STAYS))
            return
          }
          gone.delete(n.key)
          setNotices((all) => all.filter((x) => x.key !== n.key))
        }
        clearTimeout(gone.get(n.key))
        gone.set(n.key, setTimeout(leave, STAYS))
      })
      const offPersonal = model.onPersonal((keys) =>
        setNotices((all) => (all.some((n) => keys.includes(n.key)) ? all.filter((n) => !keys.includes(n.key)) : all)),
      )
      return () => {
        off()
        offPersonal()
        for (const timer of gone.values()) clearTimeout(timer)
      }
    }, [])

    // Who opened the list of their machines sees it all there, and a card would cover it.
    const atMachines = state.watched.includes('machines')
    useEffect(() => {
      if (atMachines) setNotices((all) => all.filter((n) => !n.context.machines))
    }, [atMachines])

    const drop = (key: string) => setNotices((all) => all.filter((n) => n.key !== key))
    const news = notices.filter((n) => !n.over(state))
    const showing = news.length
    // A page can open, or go, under a notice that is there.
    useLayoutEffect(() => {
      if (showing === 0) return
      const place = () => setTop(below())
      place()
      const timer = setInterval(place, PLACED_EVERY)
      return () => clearInterval(timer)
    }, [showing])
    // It is there before the first notice: a reader hears only what comes into it.
    return (
      <div aria-live="polite" className="tc-notices ph-no-capture" role="status" style={{ top }}>
        {news.map((n) => (
          <div className="tc-notice" key={n.key}>
            <button
              className="tc-notice__open"
              onClick={() => {
                drop(n.key)
                open(n)
              }}
              type="button"
            >
              <strong>{n.headline}</strong>
              <span>{n.words}</span>
            </button>
            <IconButton label="Dismiss" onClick={() => drop(n.key)} size="sm">
              <X size={16} />
            </IconButton>
          </div>
        ))}
      </div>
    )
  }
}
