/** What was begun, what goes out by itself, and what was sent, wherever that was. */

import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  EmptyState,
  IconButton,
  ShadcnTextarea,
  Skeleton,
  useConfirm,
} from '@iii-dev/console-ui'
import {
  CalendarClock,
  CircleAlert,
  Ellipsis,
  Hash,
  Lock,
  MessageCircle,
  PenLine,
  Send,
  Trash2,
  Users,
} from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { DraftItem, Hit as Found, Moment, Place, Scheduled } from '../api'
import { Avatar, CopyButton, Tile, useWhen } from '../bits'
import { getDraft, saveDraft, setDraft } from '../drafts'
import { Field, Foot, FormDialog, useSubmit } from '../form'
import { Hit, Hits, Undone } from '../hit'
import { NEEDS_A_MACHINE } from '../later'
import { useChat } from '../model'
import { say } from '../say'
import { useScreen } from '../screen'
import { wordsOf as said } from '../telling'
import { PickTime, WhenItems } from '../when'
import { Panel, PanelTabs } from './panel'

type Tab = 'drafts' | 'scheduled' | 'sent'

function PlaceGlyph({ place }: { place: Pick<Place, 'conversation' | 'kind'> | null }) {
  const { conversations, me } = useScreen()
  const c = conversations.find((x) => x.id === place?.conversation)
  if (place?.kind === 'direct') {
    const others = (c?.people ?? []).filter((p) => p.name !== me?.name)
    const one = others.length <= 1 ? (others[0] ?? c?.people[0]) : undefined
    if (one) return <Avatar person={one} />
    return (
      <Tile>
        <Users size={16} />
      </Tile>
    )
  }
  return (
    <Tile>
      {!place ? <MessageCircle size={16} /> : place.kind === 'private' ? <Lock size={16} /> : <Hash size={16} />}
    </Tile>
  )
}

const nameOf = (place: Place | null) => place?.title ?? 'A conversation you are not in'

/** Goes to where something was begun, with the caret at its end. */
function useGoTo() {
  const { openConversation, openThread } = useScreen()
  return (place: Place | null) => {
    if (!place) return
    openConversation(place.conversation, place.thread ?? undefined)
    if (place.thread) openThread(place.thread)
  }
}

function More({ children }: { children: ReactNode }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger aria-label="More" className="tc-tool" title="More">
        <Ellipsis size={16} />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="tc-menu">
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** What was taken away stays in its place, with Undo, until the view closes. */
function useGone<T>(idOf: (item: T) => string, order: (a: T, b: T) => number) {
  const [gone, setGone] = useState<readonly T[]>([])
  return {
    all: (items: readonly T[]) => {
      const here = new Set(items.map(idOf))
      const left = gone.filter((item) => !here.has(idOf(item)))
      return [...items.map((item) => ({ item, gone: false })), ...left.map((item) => ({ item, gone: true }))].sort(
        (a, b) => order(a.item, b.item),
      )
    },
    add: (item: T) => setGone((all) => [...all, item]),
    drop: (item: T) => setGone((all) => all.filter((other) => idOf(other) !== idOf(item))),
  }
}

const keyOf = (d: Pick<Place, 'conversation' | 'thread'>) => d.thread ?? d.conversation

/** What the field here has is newer than the row. */
const wordsOf = (d: DraftItem) => getDraft(keyOf(d)).text || d.text

function Drafts() {
  const { model, people, act } = useScreen()
  const goTo = useGoTo()
  const when = useWhen()
  const begun = useChat(model, (s) => s.begun)
  const gone = useGone<DraftItem>(keyOf, (a, b) => b.at - a.at)
  const rows = gone.all(begun)
  const put = (draft: DraftItem, text: string) =>
    act(async () => {
      const { conversation, thread } = draft
      await model.call('draft::set', { conversation, ...(thread ? { thread } : {}), text })
      // The field of this tab, too: it may be the one it was written in.
      setDraft(keyOf(draft), (d) => ({ ...d, text }))
      void saveDraft(keyOf(draft))
    })
  const remove = async (draft: DraftItem) => {
    gone.add({ ...draft, text: wordsOf(draft) })
    if (!(await put(draft, ''))) gone.drop(draft)
  }
  if (rows.length === 0) {
    return (
      <EmptyState
        compact
        description="What you write and don't send waits here, on all your machines."
        icon={PenLine}
        title="No drafts"
      />
    )
  }
  return (
    <Hits label="Drafts">
      {rows.map(({ item: d, gone: taken }) =>
        taken ? (
          <Undone
            key={keyOf(d)}
            onUndo={async () => {
              if (await put(d, d.text)) gone.drop(d)
            }}
          >
            Draft deleted
          </Undone>
        ) : (
          <Hit
            actions={
              d.gone ? (
                <>
                  <CopyButton label="Copy" size="xs" text={wordsOf(d)} />
                  <IconButton label="Delete" onClick={() => void remove(d)} size="xs">
                    <Trash2 size={16} />
                  </IconButton>
                </>
              ) : (
                <More>
                  <DropdownMenuItem onSelect={() => goTo(d)}>
                    <PenLine size={16} /> Edit
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={() => void remove(d)}>
                    <Trash2 size={16} /> Delete
                  </DropdownMenuItem>
                </More>
              )
            }
            at={d.gone ? when.short(d.at) : undefined}
            foot={d.gone ? 'You are not in this conversation any more' : when.short(d.at)}
            glyph={<PlaceGlyph place={d} />}
            key={keyOf(d)}
            onOpen={d.gone ? undefined : () => goTo(d)}
            text={said({ text: d.gone ? wordsOf(d) : d.text, files: [] }, people)}
            where={d.thread ? 'in a thread' : undefined}
            who={d.title}
          />
        ),
      )}
    </Hits>
  )
}

/** Other words for a message that waits. */
function EditScheduled({ message, onClose }: { message: Scheduled; onClose: () => void }) {
  const { model } = useScreen()
  const [text, setText] = useState(message.text)
  const { busy, error, submit } = useSubmit(onClose)
  return (
    <FormDialog
      onClose={onClose}
      onSubmit={submit(() => model.call('schedule::change', { id: message.id, text: text.trim(), ...model.clock }))}
      title="Edit the message"
    >
      <Field label={message.place?.kind === 'direct' ? `To ${nameOf(message.place)}` : `To #${nameOf(message.place)}`}>
        {(id) => (
          <ShadcnTextarea
            autoFocus
            dir="auto"
            id={id}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== 'Enter' || !(e.metaKey || e.ctrlKey)) return
              e.preventDefault()
              e.currentTarget.form?.requestSubmit()
            }}
            value={text}
          />
        )}
      </Field>
      <Foot
        busy={busy}
        busyLabel="Saving…"
        disabled={!text.trim() || text.trim() === message.text}
        error={error}
        label="Save"
        onCancel={onClose}
      />
    </FormDialog>
  )
}

const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1)

function Waiting() {
  const { model, people, act } = useScreen()
  const goTo = useGoTo()
  const { confirm, dialog } = useConfirm()
  const scheduled = useChat(model, (s) => s.scheduled)
  const gone = useGone<Scheduled>(
    (s) => s.id,
    (a, b) => Number(!!b.problem) - Number(!!a.problem) || a.at - b.at,
  )
  const [editing, setEditing] = useState<Scheduled | null>(null)
  const [timing, setTiming] = useState<Scheduled | null>(null)
  const rows = gone.all(scheduled)
  const change = (s: Scheduled, to: Record<string, unknown>) =>
    model.call('schedule::change', { id: s.id, ...to, ...model.clock })
  const remove = async (s: Scheduled) => {
    if (s.problem) {
      const yes = await confirm({
        title: 'Delete this message?',
        description: 'It was not sent. This cannot be undone.',
        confirmLabel: 'Delete',
        tone: 'danger',
      })
      if (yes) await act(() => model.call('schedule::remove', { id: s.id }))
      return
    }
    gone.add(s)
    if (!(await act(() => model.call('schedule::remove', { id: s.id })))) gone.drop(s)
  }
  const again = (s: Scheduled) =>
    act(async () => {
      if (!s.place) return
      const { conversation, thread } = s.place
      const waits = { conversation, ...(thread ? { thread } : {}), text: s.text, at: s.at }
      await model.call('schedule::add', { ...waits, ...model.clock })
      gone.drop(s)
    })
  const problems = [...new Set(scheduled.flatMap((s) => s.problem ?? []))]
  if (rows.length === 0) {
    return (
      <EmptyState
        compact
        description="Write a message, and choose Send later beside the button that sends it."
        icon={CalendarClock}
        title="Nothing is waiting to be sent"
      />
    )
  }
  return (
    <>
      {dialog}
      <Hits label="Scheduled">
        {rows.map(({ item: s, gone: taken }) =>
          taken ? (
            <Undone key={s.id} onUndo={() => void again(s)}>
              Message deleted
            </Undone>
          ) : (
            <Hit
              actions={
                <More>
                  <DropdownMenuItem onSelect={() => setEditing(s)}>
                    <PenLine size={16} /> Edit
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void act(() => change(s, { now: true }))}>
                    <Send size={16} /> Send now
                  </DropdownMenuItem>
                  <DropdownMenuSub>
                    <DropdownMenuSubTrigger>
                      <CalendarClock size={16} /> Change the time
                    </DropdownMenuSubTrigger>
                    <DropdownMenuSubContent className="tc-menu--sub">
                      <WhenItems
                        onChoose={(moment: Moment | null) => void (moment && act(() => change(s, { at: moment.at })))}
                        onPick={() => setTiming(s)}
                        purpose="send"
                      />
                    </DropdownMenuSubContent>
                  </DropdownMenuSub>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={() => void remove(s)}>
                    <Trash2 size={16} /> Delete
                  </DropdownMenuItem>
                </More>
              }
              foot={
                s.problem ? (
                  <span className="tc-late">
                    <CircleAlert size={16} /> Not sent
                  </span>
                ) : (
                  <>
                    <CalendarClock size={16} /> {capital(s.words)}
                  </>
                )
              }
              glyph={<PlaceGlyph place={s.place} />}
              key={s.id}
              onOpen={() => goTo(s.place)}
              text={said({ text: s.text, files: [] }, people)}
              where={s.place?.thread ? 'in a thread' : undefined}
              who={nameOf(s.place)}
            />
          ),
        )}
      </Hits>
      {problems.map((problem) => (
        <p className="tc-panel__faint tc-small tc-under" key={problem}>
          {problem}
        </p>
      ))}
      {editing ? <EditScheduled message={editing} onClose={() => setEditing(null)} /> : null}
      {timing ? (
        <PickTime
          busyButton="Changing…"
          button="Change the time"
          from={timing.problem ? null : timing.at}
          note={NEEDS_A_MACHINE}
          onChoose={(moment) => change(timing, { at: moment.at })}
          onClose={() => setTiming(null)}
          purpose="send"
          says={(words) => `Goes out ${words}.`}
          title="Change the time"
        />
      ) : null}
    </>
  )
}

function Loading() {
  // What is read at once shows nothing on the way.
  const [late, setLate] = useState(false)
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), 300)
    return () => clearTimeout(timer)
  }, [])
  return late ? (
    <div aria-label="Loading" className="tc-loading" role="status">
      {[70, 45, 60].map((width) => (
        <div className="tc-loading__row" key={width}>
          <Skeleton className="tc-loading__avatar" />
          <div>
            <Skeleton className="tc-loading__name" />
            <Skeleton className="tc-loading__text" style={{ width: `${width}%` }} />
          </div>
        </div>
      ))}
    </div>
  ) : null
}

function Sent() {
  const { model, people, act, openConversation, openThread } = useScreen()
  const when = useWhen()
  const [hits, setHits] = useState<readonly Found[] | null>(null)
  const [more, setMore] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const here = useRef(true)
  const read = useCallback(
    async (before?: number) => {
      const page = await model.call<{ hits: Found[]; more: boolean }>('message::sent', before ? { before } : {})
      if (!here.current) return
      setHits((all) => [...(before ? (all ?? []) : []), ...page.hits])
      setMore(page.more)
    },
    [model],
  )
  const begin = useCallback(() => {
    setError(null)
    read().catch((e) => here.current && setError(say(e)))
  }, [read])
  useEffect(() => {
    here.current = true
    begin()
    return () => {
      here.current = false
    }
  }, [begin])
  if (error) {
    return (
      <EmptyState
        action={{ label: 'Try again', onClick: begin }}
        compact
        description={error}
        title="What you sent could not be read"
      />
    )
  }
  if (!hits) return <Loading />
  if (hits.length === 0) {
    return (
      <EmptyState
        compact
        description="Every message you send shows here for a month."
        icon={Send}
        title="Nothing sent in the last 30 days"
      />
    )
  }
  return (
    <>
      <Hits label="Sent">
        {hits.map(({ message: m, title, kind }) => (
          <Hit
            at={when.short(m.at)}
            glyph={<PlaceGlyph place={{ conversation: m.conversation, kind }} />}
            key={m.id}
            onOpen={() => {
              openConversation(m.conversation, m.thread ?? m.id)
              if (m.thread) openThread(m.thread)
            }}
            text={said(m, people)}
            where={m.thread ? 'in a thread' : undefined}
            who={title}
          />
        ))}
      </Hits>
      {more ? (
        <Button
          onClick={() => void act(() => read(hits.at(-1)?.message.at))}
          size="sm"
          type="button"
          variant="secondary"
        >
          Show earlier ones
        </Button>
      ) : null}
    </>
  )
}

export function DraftsPanel({ tab: first, onClose }: { tab?: Tab; onClose: () => void }) {
  const { model } = useScreen()
  const begun = useChat(model, (s) => s.begun.length)
  const scheduled = useChat(model, (s) => s.scheduled.length)
  const [tab, setTab] = useState<Tab>(first ?? (begun === 0 && scheduled > 0 ? 'scheduled' : 'drafts'))
  // The line over the field asks for a part of it while another is open.
  useEffect(() => {
    if (first) setTab(first)
  }, [first])
  return (
    <Panel
      onClose={onClose}
      tabs={
        <PanelTabs
          onChange={setTab}
          tabs={[
            { id: 'drafts', label: 'Drafts', count: begun },
            { id: 'scheduled', label: 'Scheduled', count: scheduled },
            { id: 'sent', label: 'Sent' },
          ]}
          value={tab}
        />
      }
      title="Drafts & sent"
    >
      {tab === 'drafts' ? <Drafts /> : tab === 'scheduled' ? <Waiting /> : <Sent />}
    </Panel>
  )
}
