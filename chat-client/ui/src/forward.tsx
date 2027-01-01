/** A message that is passed on: how it is shown, and the dialog that does it. */

import { Checkbox, Input, SearchField, StatusPanel } from '@iii-dev/console-ui'
import { Check, Clock, Globe, Hash, Lock, Users } from '@iii-workers/icons'
import { type KeyboardEvent, useMemo, useRef, useState } from 'react'
import type { Forwarded, Message } from './api'
import { Avatar, useWhen } from './bits'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { forwarded, MOST, matches, nameAll, type Place, places, type Went, wentTo } from './places'
import { Text } from './rich'
import { useScreen } from './screen'
import { wordsOf } from './telling'

/** Where it was: "#launch", or that it was somewhere only a few can read. */
const inWhere = (title: string | null) => (title === null ? 'in a private conversation' : `in ${title}`)

/** In the message that passes it on: who wrote what, on one line. A press on the words shows all of them. */
export function ForwardQuote({ message: m }: { message: Message }) {
  const { openLink, people } = useScreen()
  const when = useWhen()
  const [all, setAll] = useState(false)
  const { forward: f } = m
  if (!f) return null
  if (f.deleted) {
    return (
      <div className="tc-quote">
        <span className="tc-quote__words">The message was deleted</span>
      </div>
    )
  }
  const from = `${f.person.display_name}, ${inWhere(f.title)}`
  const words = wordsOf({ text: f.text, files: [] }, people)
  return (
    <div className="tc-quote" data-all={all ? '' : undefined}>
      {f.can_open ? (
        <button
          className="tc-quote__from"
          onClick={() => openLink({ message: f.message })}
          title={when.full(f.at)}
          type="button"
        >
          {from}
        </button>
      ) : (
        <strong className="tc-quote__from" title={when.full(f.at)}>
          {from}
        </strong>
      )}
      {all ? <time dateTime={new Date(f.at).toISOString()}>{when.short(f.at)}</time> : null}
      {words ? (
        all ? (
          <>
            <Text text={f.text} whole />
            <button aria-expanded className="tc-link" onClick={() => setAll(false)} type="button">
              Show less
            </button>
          </>
        ) : (
          <button
            aria-expanded={false}
            className="tc-quote__words"
            onClick={() => setAll(true)}
            title="Show all of it"
            type="button"
          >
            {words}
          </button>
        )
      ) : null}
    </div>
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

/** As it will stand there, with all of its words. Who passes on what was passed on names the first author. */
function Shown({ message: m, title }: { message: Message; title: string | null }) {
  const { person, at, text } = m.forward ?? m
  const when = useWhen()
  return (
    <div className="tc-quote" data-all="">
      <strong className="tc-quote__from">
        {person.display_name}, {inWhere(m.forward ? m.forward.title : title)}
      </strong>
      <time dateTime={new Date(at).toISOString()} title={when.full(at)}>
        {when.short(at)}
      </time>
      {text ? <Text text={text} whole /> : null}
      {m.files.length > 0 ? <span>{m.files.map((f) => f.name).join(', ')}</span> : null}
    </div>
  )
}
