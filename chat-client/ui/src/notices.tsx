/**
 * New messages while the person looks elsewhere: a card over the console, and a notification of the computer when
 * this browser is not in front.
 */

import { type Host, IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { Message } from './api'
import type { ChatModel } from './model'
import { plain } from './parse'

export const PAGE_ID = 'chat-client'
const STAYS = 8_000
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
  conversation: string
  title: string
  message: Message
}

function words(message: Message): string {
  const text = plain(message.text)
  if (text) return text.length > 160 ? `${text.slice(0, 160)}…` : text
  const [file, ...more] = message.files
  return file ? `Sent ${file.name}${more.length ? ` and ${more.length} more` : ''}` : 'Sent a message'
}

/** `#general` and who wrote, or only who wrote when the conversation is with them. */
const headline = (n: Notice) =>
  n.title === n.message.person.display_name ? n.title : `${n.message.person.display_name} in ${n.title}`

export function createNotices(host: Host, model: ChatModel) {
  const open = (n: Notice) =>
    host.panels?.open({
      pageId: PAGE_ID,
      context: { conversation: n.conversation, message: n.message.id, thread: n.message.thread },
    })

  return function Notices() {
    const [notices, setNotices] = useState<Notice[]>([])
    const timers = useRef(new Map<string, ReturnType<typeof setTimeout>>())
    // The notices keep the chat's one observer alive while no page of it is open.
    const conversations = useSyncExternalStore(model.subscribe, () => model.state.conversations)

    useEffect(() => {
      const gone = timers.current
      const off = model.onArrived(({ conversation, title, message }) => {
        if (model.isWatched(message.thread ?? conversation)) return
        const n: Notice = { key: message.id, conversation, title, message }
        if (!document.hasFocus() && notifyState() === 'on') {
          // The same `tag` from every open tab is one notification.
          const shown = new Notification(headline(n), { body: words(message), tag: message.id })
          shown.onclick = () => {
            window.focus()
            open(n)
            shown.close()
          }
        }
        setNotices((all) => [...all.filter((x) => x.key !== n.key), n].slice(-MOST))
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
      return () => {
        off()
        for (const timer of gone.values()) clearTimeout(timer)
      }
    }, [])

    const drop = (key: string) => setNotices((all) => all.filter((n) => n.key !== key))
    // What was read meanwhile, here or on another machine, is not news.
    const news = notices.filter((n) => {
      const c = conversations?.find((x) => x.id === n.conversation)
      return !c || c.seen < n.message.seq
    })
    if (news.length === 0) return null
    return (
      <div aria-live="polite" className="tc-notices ph-no-capture">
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
              <strong>{headline(n)}</strong>
              <span>{words(n.message)}</span>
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
