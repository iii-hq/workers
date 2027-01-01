import { useEffect, useRef, useState } from 'react'
import { toastManager } from '@/components/ui/Toast'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import type { ChatWindows } from '@/lib/chat-windows'
import { useConversationsCtx } from '@/lib/conversations-context'
import { getIiiClient } from '@/lib/iii-client'
import { type Notice, noticesHarness } from '@/lib/notices/harness'
import { getNoticeSettings } from '@/lib/notices/settings'
import { type Notices, pageNotices, startNotices } from '@/lib/notices/start'
import { noticeName, systemWords } from '@/lib/notices/words'
import { notificationsWorker, withWorker } from '@/lib/notices/worker'
import { getSession } from '@/lib/sessions/api'
import { NoticeToasts } from './NoticeToasts'
import { SwitchedToasts } from './SwitchedToasts'
import { WayToasts } from './WayToasts'

/**
 * What the harness has to say about chats, and what anybody sends with
 * `notifications::send`, in this window: the toasts, the system's notices and
 * the sound. Without the harness's notices every browser keeps ringing its own
 * bell; without the notifications worker nobody sends anything.
 */
export function NoticesHost(props: {
  windows: ChatWindows
  /** The settings lie over the chats. */
  covered: boolean
  uncover: () => void
}) {
  const real = getDefaultBackend().id === 'real'
  const { notices, notifications, notificationWays } = useChatCapabilities(real)
  const { conversations, conversationRecords } = useConversationsCtx()
  const titleOf = (session_id: string) =>
    noticeName({ session_id }, conversationRecords ?? conversations)
  return (
    <>
      {notices || notifications ? (
        <NoticesOfThisWindow
          // The harness tells of chats from now on, or no longer.
          key={String(notices)}
          {...props}
          chats={notices}
          sent={notifications}
        />
      ) : null}
      {notificationWays ? <WayToasts /> : null}
      {notifications ? <SwitchedToasts name={titleOf} /> : null}
    </>
  )
}

function NoticesOfThisWindow({
  windows,
  covered,
  uncover,
  chats,
  sent,
}: {
  windows: ChatWindows
  covered: boolean
  uncover: () => void
  /** The harness tells of chats. */
  chats: boolean
  /** The notifications worker is there. */
  sent: boolean
}) {
  const { conversations, conversationRecords, openConversation } =
    useConversationsCtx()
  const [notices, setNotices] = useState<Notices | null>(null)

  const listed = conversationRecords ?? conversations
  const name = (notice: Notice) => noticeName(notice, listed)

  const openChat = (notice: Notice) => {
    if (covered) uncover()
    // Several chats: the console itself, which has them in its list.
    if (notice.chats) return
    const id = notice.session_id
    if (!id || id === windows.own) return
    // From the click itself: later the browser would not bring it forward.
    if (windows.place(id) === 'away') {
      windows.open(id)
      return
    }
    if (listed.some((c) => c.id === id)) {
      openConversation(id)
      return
    }
    // Not in this list: it may be older than what is loaded, or gone.
    void getSession(id).then(
      (meta) => {
        if (meta) openConversation(id)
        else sayGone()
      },
      () => openConversation(id),
    )
  }

  const latest = useRef({ listed, openChat, covered, sent })
  useEffect(() => {
    latest.current = { listed, openChat, covered, sent }
  })

  useEffect(() => {
    let over = false
    let running: Notices | undefined
    void getIiiClient()
      .then((client) => {
        if (over) return
        const harness = chats ? noticesHarness(client) : null
        running = startNotices({
          ...pageNotices,
          window,
          harness: withWorker(
            harness,
            notificationsWorker(client),
            () => latest.current.sent,
          ),
          host: {
            // For the system's notices. The choice as it is now: it is asked
            // before this draws again.
            name: (notice) =>
              systemWords(
                notice,
                noticeName(notice, latest.current.listed),
                getNoticeSettings(),
              ),
            openChat: (notice) => latest.current.openChat(notice),
          },
          covered: () => latest.current.covered,
        })
        setNotices(running)
      })
      // No engine yet: the capability brings this back with it.
      .catch(() => {})
    return () => {
      over = true
      running?.stop()
      setNotices(null)
    }
  }, [chats])

  // The worker came while this page was open.
  const had = useRef(sent)
  useEffect(() => {
    if (sent && !had.current) notices?.again()
    had.current = sent
  }, [notices, sent])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `covered` is read through `latest`; this says that it changed.
  useEffect(() => notices?.look(), [notices, covered])

  return notices ? <NoticeToasts desk={notices.desk} name={name} /> : null
}

function sayGone() {
  toastManager.add({
    id: 'notice-chat-gone',
    title: 'This chat is gone',
    description: 'It was deleted.',
  })
}
