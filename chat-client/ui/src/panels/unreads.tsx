/** Everything that is new, by conversation. Reading it here marks nothing: that is what its buttons do. */

import { Badge, EmptyState, IconButton } from '@iii-dev/console-ui'
import { ArrowLeft, ChevronDown, ChevronRight, Inbox, MailCheck } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { Unreads as Answer, Conversation, Mark } from '../api'
import { ActButton, Avatar } from '../bits'
import { KindGlyph, useActions } from '../conversation'
import { MessageRow } from '../message'
import type { MessageActions } from '../message-actions'
import { useChat } from '../model'
import { follows } from '../order'
import { Loading, NotRead, NotReadAgain } from '../pages'
import { oneAtATime } from '../reads'
import { useRows } from '../rows'
import { say } from '../say'
import { useScreen } from '../screen'
import { changed, follow, marked, summary, type Unread } from '../unreads'

/** Messages of a conversation after "Show all". */
const ALL = 200

export function Unreads({ onClose }: { onClose: () => void }) {
  const { model, act, narrow, openConversation, openThread } = useScreen()
  const [all, setAll] = useState<readonly Unread[] | null>(null)
  const [more, setMore] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set())
  /** Where the marks were that moved last: once nothing is left, all of them can be undone at the top. */
  const [before, setBefore] = useState<readonly Mark[] | null>(null)
  const list = useRef<HTMLDivElement>(null)
  const rows = useRows(list)

  const read = useMemo(
    () =>
      oneAtATime(async () => {
        try {
          const now = await model.call<Answer>('unread::list')
          setAll((was) => follow(was ?? [], now))
          setMore(now.more)
          setError(null)
        } catch (e) {
          setError(say(e))
        }
      }),
    [model],
  )
  // Whatever is read or comes in changes one of these.
  const signs = useChat(
    model,
    useCallback((s) => (s.conversations ?? []).map((c) => (c.muted ? '' : `${c.id} ${c.unread} ${c.seen}`)).join(), []),
  )
  useEffect(() => void read(), [read, signs])
  useEffect(
    () =>
      model.onEvent((event) => {
        if (event.type === 'messages') setAll((was) => was && changed(was, event.messages, event.gone))
        if (event.type === 'reload') void read()
      }),
    [model, read],
  )

  const { actions: base, dialog } = useActions(
    null,
    useCallback(() => {}, []),
  )
  const actions = useMemo(
    (): MessageActions => ({
      ...base,
      reply: (m) => {
        openConversation(m.conversation, m.id)
        openThread(m.id)
      },
      unread: undefined,
    }),
    [base, openConversation, openThread],
  )

  const mark = (which: readonly Unread[]) =>
    act(async () => {
      const marks = which.map((it) => ({ conversation: it.conversation.id, seq: it.last }))
      const answer = await model.call<{ before: Mark[] }>('unread::mark', { marks })
      const ids = new Set(marks.map((m) => m.conversation))
      setAll((was) => was && marked(was, ids, answer.before))
      setBefore(answer.before)
    })
  const undo = (marks: readonly Mark[]) =>
    act(async () => {
      await model.call('unread::mark', { marks })
      const ids = new Set(marks.map((m) => m.conversation))
      setAll((was) => was?.map((it) => (ids.has(it.conversation.id) ? { ...it, read: null } : it)) ?? null)
      setBefore(null)
      void read()
    })
  const showAll = (it: Unread) =>
    act(async () => {
      const { id } = it.conversation
      const answer = await model.call<Answer>('unread::list', { conversation: id, limit: ALL })
      const [whole] = answer.conversations
      if (whole)
        setAll((was) => was?.map((u) => (u.conversation.id === id ? { ...whole, read: null, whole: true } : u)) ?? null)
    })
  const fold = (id: string) =>
    setFolded((was) => {
      const next = new Set(was)
      if (!next.delete(id)) next.add(id)
      return next
    })

  const open = (all ?? []).filter((it) => !it.read)
  const messages = open.reduce((sum, it) => sum + it.conversation.unread, 0)
  const back = before && open.length === 0 ? before : null
  return (
    <section aria-label="Unreads" className="tc-talk">
      {dialog}
      <header className="tc-bar">
        {narrow ? (
          <IconButton label="Back" onClick={onClose} size="md">
            <ArrowLeft size={16} />
          </IconButton>
        ) : null}
        <span className="tc-bar__title">
          <Inbox size={16} />
          <strong>Unreads</strong>
          {open.length > 0 ? <span className="tc-bar__topic">{summary(messages, open.length + more)}</span> : null}
        </span>
        {back ? (
          <ActButton onAct={() => undo(back)} size="sm" variant="secondary">
            Undo
          </ActButton>
        ) : open.length > 0 ? (
          <ActButton onAct={() => mark(open)} size="sm" variant="secondary">
            <MailCheck size={16} /> Mark all as read
          </ActButton>
        ) : null}
      </header>
      <div className="tc-list tc-unreads" ref={list} {...rows.handlers}>
        {error && all ? <NotReadAgain error={error} onAgain={() => void read()} /> : null}
        {!all ? (
          error ? (
            <NotRead error={error} onAgain={() => void read()} title="This could not be read" />
          ) : (
            <Loading />
          )
        ) : all.length === 0 ? (
          <EmptyState description="Nothing new in your conversations." icon={Inbox} title="You are up to date" />
        ) : (
          <>
            {all.map((it) => {
              const { id, title } = it.conversation
              if (it.read) {
                const mark = it.read.before
                return (
                  <div className="tc-unread__read" key={id} role="status">
                    <Glyph conversation={it.conversation} />
                    <span>
                      <strong>{title}</strong> is marked as read
                    </span>
                    {mark ? (
                      <button className="tc-link" onClick={() => void undo([mark])} type="button">
                        Undo
                      </button>
                    ) : null}
                  </div>
                )
              }
              return (
                <Part
                  actions={actions}
                  folded={folded.has(id)}
                  item={it}
                  key={id}
                  onFold={() => fold(id)}
                  onMark={() => mark([it])}
                  onShowAll={() => showAll(it)}
                />
              )
            })}
            {more > 0 ? (
              <p className="tc-panel__faint tc-unreads__more">
                And {more} more {more === 1 ? 'conversation' : 'conversations'}: they stand here once these are read.
              </p>
            ) : null}
          </>
        )}
      </div>
    </section>
  )
}

function Glyph({ conversation: c }: { conversation: Conversation }) {
  const { me } = useScreen()
  const others = c.people.filter((p) => p.name !== me?.name)
  return c.kind === 'direct' && others.length <= 1 ? (
    <Avatar person={others[0] ?? c.people[0]} size="sm" />
  ) : (
    <KindGlyph conversation={c} />
  )
}

function Part({
  item: it,
  folded,
  actions,
  onFold,
  onMark,
  onShowAll,
}: {
  item: Unread
  folded: boolean
  actions: MessageActions
  onFold: () => void
  onMark: () => Promise<unknown>
  onShowAll: () => Promise<unknown>
}) {
  const { outside } = useScreen()
  const { conversation: c, messages, more } = it
  const canWrite = !outside && c.member && !c.archived && !c.blocked
  return (
    <section aria-label={c.title} className="tc-unread">
      <header className="tc-unread__head">
        <button aria-expanded={!folded} className="tc-unread__fold" onClick={onFold} type="button">
          {folded ? <ChevronRight size={16} /> : <ChevronDown size={16} />}
          <Glyph conversation={c} />
          <strong>{c.title}</strong>
          <Badge>{c.unread}</Badge>
        </button>
        <ActButton onAct={onMark} size="sm" variant="quiet">
          Mark as read
        </ActButton>
      </header>
      {folded
        ? null
        : messages.map((m, i) => (
            <MessageRow
              actions={actions}
              canWrite={canWrite}
              grouped={follows(messages[i - 1], m)}
              highlighted={false}
              key={m.id}
              message={m}
            />
          ))}
      {!folded && more > 0 ? (
        <ActButton className="tc-unread__all" onAct={onShowAll} size="sm" variant="quiet">
          {c.unread > ALL ? `Show the first ${ALL} of ${c.unread}` : `Show all ${c.unread}`}
        </ActButton>
      ) : null}
    </section>
  )
}
