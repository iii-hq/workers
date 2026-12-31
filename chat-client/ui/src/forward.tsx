/** A message that is passed on: how it is shown, and the dialog that does it. */

import { Checkbox, Input, SearchField, StatusPanel } from '@iii-dev/console-ui'
import { Check, Clock, Globe, Hash, Lock, Users } from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, useMemo, useRef, useState } from 'react'
import type { Forwarded, Message, PersonRef } from './api'
import { Avatar, useWhen } from './bits'
import { Files } from './files'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { forwarded, MOST, matches, nameAll, type Place, places, type Went, wentTo } from './places'
import { Text } from './rich'
import { useScreen } from './screen'

/** The words of a card fold after this many lines, however wide it is. */
const LONG = 8

function Card({
  who,
  from,
  at,
  text,
  gone,
  children,
}: {
  who: PersonRef
  from: ReactNode
  at: number
  text: string
  gone?: boolean
  children?: ReactNode
}) {
  const when = useWhen()
  const [all, setAll] = useState(false)
  const long = text.split('\n').length > LONG || text.length > LONG * 90
  if (gone) {
    return (
      <div className="tc-forward">
        <p className="tc-message__gone">The message was deleted</p>
      </div>
    )
  }
  return (
    <div className="tc-forward">
      <div className="tc-forward__head">
        <Avatar person={who} size="sm" />
        <strong>{who.display_name}</strong>
        <span>{from}</span>
        <time dateTime={new Date(at).toISOString()} title={when.full(at)}>
          {when.short(at)}
        </time>
      </div>
      {text ? (
        <div className="tc-forward__text" data-folded={long && !all ? '' : undefined}>
          <Text text={text} whole />
        </div>
      ) : null}
      {long ? (
        <button aria-expanded={all} className="tc-link" onClick={() => setAll(!all)} type="button">
          {all ? 'Show less' : 'Show all'}
        </button>
      ) : null}
      {children}
    </div>
  )
}

/** In the message that passes it on. */
export function ForwardCard({ message: m }: { message: Message }) {
  const { openLink } = useScreen()
  const { forward: f } = m
  if (!f) return null
  const from =
    f.title === null ? (
      'from a private conversation'
    ) : f.can_open ? (
      <>
        from{' '}
        <button className="tc-forward__from" onClick={() => openLink({ message: f.message })} type="button">
          {f.title}
        </button>
      </>
    ) : (
      `from ${f.title}`
    )
  return (
    <Card at={f.at} from={from} gone={f.deleted} text={f.text} who={f.person}>
      <Files message={m} />
    </Card>
  )
}

const Glyph = ({ place: p }: { place: Place }) =>
  p.person ? (
    <Avatar person={p.person} size="sm" />
  ) : (
    <span className="tc-picker__glyph">
      {p.kind === 'open' ? <Hash size={16} /> : p.kind === 'private' ? <Lock size={16} /> : <Users size={16} />}
    </span>
  )

/** Stands over the field of the conversation that the message was passed on from. */
export function WentTo({ went }: { went: Went | null }) {
  const { openConversation, status } = useScreen()
  const { open } = went ?? {}
  return went ? (
    <p className="tc-line" role="status">
      {status.online ? <Check size={16} /> : <Clock size={16} />}
      <span>{forwarded(went.names, status.online)}</span>
      {open ? (
        <button className="tc-link" onClick={() => openConversation(open)} type="button">
          Open
        </button>
      ) : null}
    </p>
  ) : null
}

export function ForwardDialog({ message: m, onClose }: { message: Message; onClose: (went: Went | null) => void }) {
  const { model, conversations, people } = useScreen()
  const [query, setQuery] = useState('')
  const [chosen, setChosen] = useState<readonly string[]>([])
  /** The chosen ones stand on top, once the person is out of the list: it does not move under who ticks. */
  const [first, setFirst] = useState<readonly string[]>([])
  const list = useRef<HTMLUListElement>(null)
  const [goesOn, setGoesOn] = useState(false)
  const [note, setNote] = useState('')
  // The same for every try: what went out does not go again.
  const [id] = useState(() => crypto.randomUUID())
  /** Where it is already, also when another try is needed for the rest. */
  const sent = useRef<{ to: string; conversation: string }[]>([])
  const close = () => onClose(wentTo(all, sent.current, m.conversation))
  const { busy, error, submit } = useSubmit(close)
  const all = useMemo(() => places(conversations, people), [conversations, people])
  const found = useMemo(
    () => [
      ...all.filter((p) => first.includes(p.to)),
      ...all.filter((p) => !first.includes(p.to) && (!query.trim() || matches(p, query))),
    ],
    [all, first, query],
  )
  const from = conversations.find((c) => c.id === m.conversation)
  const secret = from !== undefined && from.kind !== 'open'
  const warn = secret && all.some((p) => p.open && chosen.includes(p.to))
  const full = chosen.length >= MOST
  const names = nameAll(all, chosen)

  const look = (element: HTMLUListElement | null) => {
    setGoesOn(!!element && element.scrollHeight - element.scrollTop - element.clientHeight > 4)
  }
  const settle = () => {
    if (chosen.length === first.length && chosen.every((to) => first.includes(to))) return
    setFirst(chosen)
    if (list.current) list.current.scrollTop = 0
  }

  const search = (next: string) => {
    setQuery(next)
    setFirst(chosen)
  }
  const toggle = (to: string) =>
    setChosen((now) => (now.includes(to) ? now.filter((x) => x !== to) : now.length < MOST ? [...now, to] : now))
  const step = (e: KeyboardEvent<HTMLElement>) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    const stops = [
      ...e.currentTarget.querySelectorAll<HTMLElement>(
        'input:not([aria-hidden]), [role="checkbox"]:not([aria-disabled="true"])',
      ),
    ]
    const next = stops[stops.indexOf(e.target as HTMLElement) + (e.key === 'ArrowDown' ? 1 : -1)]
    if (!next) return
    e.preventDefault()
    next.focus()
  }
  const send = async () => {
    const { sent: now, failed } = await model.call<Forwarded>('message::forward', {
      message: m.id,
      to: chosen,
      note: note.trim(),
      anyway: warn,
      id,
    })
    const went = chosen.filter((to) => !failed.some((f) => f.to === to))
    sent.current.push(...went.map((to, i) => ({ to, conversation: now[i]?.conversation ?? to })))
    if (failed.length === 0) return
    // Only those are left to try.
    setChosen(failed.map((f) => f.to))
    setFirst(failed.map((f) => f.to))
    const missed = nameAll(
      all,
      failed.map((f) => f.to),
    )
    throw new Error(`Not sent to ${missed}: ${failed[0].error}`)
  }
  return (
    <FormDialog onClose={close} onSubmit={submit(send)} title="Forward message">
      <Field label={names ? `Send to ${names}` : 'Send to'}>
        {(id) => (
          // biome-ignore lint/a11y/noStaticElementInteractions: the arrows go through the fields in it
          <div className="tc-picker" onKeyDown={step}>
            <SearchField
              aria-label="Find people and channels"
              autoFocus={matchMedia('(pointer: fine)').matches}
              id={id}
              onChange={search}
              onKeyDown={(e) => {
                if (e.key !== 'Enter') return
                e.preventDefault()
                const one = found.find((p) => !chosen.includes(p.to))
                if (!query.trim() || !one || full) return
                toggle(one.to)
                setFirst([...chosen, one.to])
                setQuery('')
              }}
              placeholder="Find people and channels"
              value={query}
            />
            {found.length > 0 ? (
              <div className="tc-picker__list" data-more={goesOn ? '' : undefined}>
                <ul
                  className="tc-picker__few"
                  onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && settle()}
                  onPointerLeave={settle}
                  onScroll={(e) => look(e.currentTarget)}
                  // Each time that the list was drawn: another one may be longer than what is seen.
                  ref={(element) => {
                    list.current = element
                    look(element)
                  }}
                >
                  {found.map((p) => (
                    <li key={p.to}>
                      <Checkbox
                        checked={chosen.includes(p.to)}
                        disabled={full && !chosen.includes(p.to)}
                        label={
                          <span className="tc-picker__person">
                            <Glyph place={p} />
                            <span>
                              {p.title}
                              {p.person?.me ? ' (you)' : ''}
                            </span>
                            {p.note ? <small>{p.note}</small> : null}
                          </span>
                        }
                        onChange={() => toggle(p.to)}
                      />
                    </li>
                  ))}
                </ul>
              </div>
            ) : (
              <p className="tc-picker__none">Nobody and no channel of yours is called that.</p>
            )}
            {full ? <p className="tc-picker__none">Up to {MOST} at a time.</p> : null}
          </div>
        )}
      </Field>
      <Field label="Add a note (optional)">
        {(id) => <Input id={id} maxLength={2000} onChange={setNote} value={note} />}
      </Field>
      <Shown message={m} title={secret || !from ? null : `#${from.title}`} />
      {warn ? (
        <StatusPanel
          className="tc-told"
          headline="Everyone on the team will be able to read this message."
          icon={<Globe size={16} />}
          role="status"
          variant="warn"
        />
      ) : null}
      <Foot
        busy={busy}
        busyLabel="Sending…"
        disabled={chosen.length === 0}
        error={error}
        label={warn ? 'Forward anyway' : 'Forward'}
        onCancel={close}
      />
    </FormDialog>
  )
}

/** As it will stand there. Who passes on what was passed on names the first author. */
function Shown({ message: m, title }: { message: Message; title: string | null }) {
  const from = m.forward ? m.forward.title : title
  return (
    <Card
      at={m.forward?.at ?? m.at}
      from={from ? `from ${from}` : 'from a private conversation'}
      text={m.forward?.text ?? m.text}
      who={m.forward?.person ?? m.person}
    >
      {m.files.length > 0 ? (
        <span className="tc-panel__faint tc-small">{m.files.map((f) => f.name).join(', ')}</span>
      ) : null}
    </Card>
  )
}
