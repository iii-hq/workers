import {
  type ExtensionIii,
  type Host,
  Popover,
  PopoverContent,
  PopoverTrigger,
  ShadcnButton,
  ShadcnSwitch,
} from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { Bell } from '@iii-workers/icons'
import { useCallback, useEffect, useState } from 'react'
import {
  type AgentProfile,
  api,
  type Inbox,
  type InboxNotice,
  NOTICE_FN,
  type NoticeKind,
  plainError,
  TICKET_PAGE_ID,
} from '../shared'
import { signedName } from '../ui/avatar'
import type { Boards } from './boards'

const DID: Record<NoticeKind, string> = {
  assigned: 'assigned this to you',
  question: 'asks you',
  mention: 'mentioned you',
  reply: 'replied to you',
  comment: 'commented',
}

const sentence = (notice: InboxNotice, agents: readonly AgentProfile[]) =>
  `${signedName(notice.by, notice.owner, agents)} ${DID[notice.kind] ?? 'wrote'}`

/* ── this browser's notifications ─────────────────────────────────────── */

const NOTIFY_KEY = 'kanban:notify'
const canNotify = () => typeof Notification !== 'undefined'

const notifying = (): boolean => {
  try {
    return canNotify() && Notification.permission === 'granted' && localStorage.getItem(NOTIFY_KEY) === 'on'
  } catch {
    return false
  }
}

/** Ask the browser when they are turned on. The answer is what the switch shows. */
async function setNotifying(on: boolean): Promise<boolean> {
  if (!canNotify()) return false
  if (on && Notification.permission !== 'granted') await Notification.requestPermission()
  try {
    localStorage.setItem(NOTIFY_KEY, on ? 'on' : 'off')
  } catch {
    return false
  }
  return notifying()
}

/** Dispatched on window for each notice that arrives, and after some are read: the bells read the inbox again. */
const INBOX_EVENT = 'kanban:inbox-changed'
const inboxChanged = () => window.dispatchEvent(new CustomEvent(INBOX_EVENT))

/** Hear every notice for as long as the Console is open, whether or not a Kanban page is. */
export function watchNotices(host: Host): () => void {
  const handlerId = 'iii::kanban-ui::notices'
  const offHandler = host.iii.on<InboxNotice>(handlerId, (notice) => {
    inboxChanged()
    // The person is looking at the Console: the bell is enough.
    if (!notice?.ticket_key || !notifying() || document.hasFocus()) return
    // One per notice, however many tabs hear it: the tag is what makes the browser see that.
    const shown = new Notification(`${notice.ticket_key} · ${sentence(notice, [])}`, {
      body: notice.text || notice.ticket_title,
      tag: notice.id,
    })
    shown.onclick = () => {
      window.focus()
      void markRead(host.iii, { ids: [notice.id] })
      host.panels?.open({ pageId: TICKET_PAGE_ID, context: { id: notice.ticket_key, board: notice.board ?? 'local' } })
      shown.close()
    }
  })
  const offObserver = host.iii.observe(NOTICE_FN, `${handlerId}::${host.iii.browserId}`)
  return () => {
    offObserver()
    offHandler()
  }
}

async function markRead(iii: ExtensionIii, payload: { ids: string[] } | { up_to: string }) {
  await api.inboxRead(iii, payload)
  inboxChanged()
}

/* ── the bell ─────────────────────────────────────────────────────────── */

/** What waits for you on both boards. A notice opens its ticket, and is read then. */
export function InboxBell({
  fresh,
  boards,
  host,
  agents,
  onOpen,
}: {
  fresh: boolean
  boards: Boards | null
  host: Host
  agents: readonly AgentProfile[]
  /** A ticket of the board on screen. */
  onOpen: (key: string) => void
}) {
  const [open, setOpen] = useState(false)
  const [inbox, setInbox] = useState<Inbox | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [notify, setNotify] = useState(notifying)
  const read = useCallback(async () => {
    try {
      setInbox(await api.inbox(host.iii))
      setError(null)
    } catch (caught) {
      setError(plainError(caught))
    }
  }, [host])
  useEffect(() => {
    setInbox(null)
    void read()
    const onVisible = () => {
      if (document.visibilityState === 'visible') void read()
    }
    window.addEventListener(INBOX_EVENT, read)
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      window.removeEventListener(INBOX_EVENT, read)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [read])
  const mark = (payload: { ids: string[] } | { up_to: string }) =>
    void markRead(host.iii, payload).catch((caught) => setError(plainError(caught)))

  const go = (notice: InboxNotice) => {
    setOpen(false)
    if (!notice.read) mark({ ids: [notice.id] })
    const which = notice.board ?? 'local'
    if (boards && boards.which !== which) boards.change(which, { ticket: notice.ticket_key })
    else onOpen(notice.ticket_key)
  }

  const unread = inbox?.unread ?? 0
  const notices = inbox?.notices ?? []
  return (
    <Popover
      onOpenChange={(next: boolean) => {
        setOpen(next)
        if (next) void read()
      }}
      open={open}
    >
      <PopoverTrigger
        render={
          <ShadcnButton
            aria-label={unread > 0 ? `Inbox, ${unread} unread` : 'Inbox'}
            className="kb-inbox-trigger"
            size="icon-sm"
            type="button"
            variant="ghost"
          >
            <Bell size={16} />
            {unread > 0 ? <span className="kb-inbox-trigger__count">{unread > 99 ? '99+' : unread}</span> : null}
          </ShadcnButton>
        }
      />
      <PopoverContent align="end" className="kb-inbox">
        <header className="kb-inbox__head">
          <h2 className="kb-inbox__title">Inbox</h2>
          <span className="kb-section__spacer" />
          {unread > 0 && notices[0] ? (
            <ShadcnButton disabled={!fresh} onClick={() => mark({ up_to: notices[0].at })} size="xs" type="button" variant="ghost">
              Mark all read
            </ShadcnButton>
          ) : null}
        </header>
        {(error ?? inbox?.team_error) ? (
          <p className="kb-inbox__note" role="alert">
            {error ? `The inbox could not be read: ${error}` : `Without the team board: ${inbox?.team_error}`}
          </p>
        ) : null}
        {inbox && notices.length === 0 ? (
          <p className="kb-inbox__note">Nothing yet. Tickets, questions, mentions and comments for you land here.</p>
        ) : null}
        <ul className="kb-inbox__list">
          {notices.map((notice) => (
            <li key={`${notice.board ?? 'local'}:${notice.id}`}>
              <button
                className="kb-inbox__row"
                disabled={!fresh}
                data-unread={notice.read ? undefined : 'true'}
                onClick={() => go(notice)}
                type="button"
              >
                <span className="kb-inbox__line">
                  <span className="kb-inbox__who">
                    {notice.read ? null : <span className="kb-sr-only">Unread: </span>}
                    {sentence(notice, agents)}
                  </span>
                  <time dateTime={notice.at} title={new Date(notice.at).toLocaleString()}>
                    {formatRelative(notice.at)}
                  </time>
                </span>
                <span className="kb-inbox__ticket">
                  <span className="kb-mono">{notice.ticket_key}</span> {notice.ticket_title}
                </span>
                {notice.text ? <span className="kb-inbox__text">{notice.text}</span> : null}
              </button>
            </li>
          ))}
        </ul>
        {!canNotify() ? null : Notification.permission === 'denied' ? (
          <p className="kb-inbox__foot kb-team-row__hint">This browser blocks notifications from the Console.</p>
        ) : (
          <label className="kb-inbox__foot">
            <ShadcnSwitch checked={notify} onCheckedChange={(on: boolean) => void setNotifying(on).then(setNotify)} />
            Notify me in this browser
          </label>
        )}
      </PopoverContent>
    </Popover>
  )
}
