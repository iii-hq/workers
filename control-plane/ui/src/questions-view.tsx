/**
 * Several questions of one request, answered where they are seen: one at a time with all in view, and sent together. In a
 * place of 640 px or more they are a column with each answer under its name; in a narrower one, a bar over the open one.
 */

import { Input } from '@iii-dev/console-ui'
import { Check, LoaderCircle } from '@iii-workers/icons'
import { useEffect, useId, useRef, useState } from 'react'
import { Button, useHeld } from './held'
import { answersOfAll, type Given, kindWords, leftFrom, pick, pickOwn, said, splitQuestion } from './questions'
import type { AskedQuestion } from './types'

export function QuestionSet({
  asked,
  given,
  busy,
  refused,
  onGive,
  onSend,
  onLeave,
}: {
  asked: readonly AskedQuestion[]
  given: Given[]
  busy: boolean
  /** Why the machine did not take them. */
  refused: string | null
  onGive: (next: Given[]) => void
  onSend: (input: ReturnType<typeof answersOfAll>) => void
  /** Every one was left to the agent: that is no answer, it is the request put aside. */
  onLeave: () => void
}) {
  const id = useId()
  const held = useHeld()
  const [open, setOpen] = useState(() => Math.max(0, asked.findIndex((q, i) => !said(q, given[i]))))
  const title = useRef<HTMLSpanElement>(null)
  const pointer = useRef(false)
  // Opened, and after Next: the person goes on from the question itself.
  const [turned, setTurned] = useState(0)
  useEffect(() => title.current?.focus(), [turned])
  const q = asked[open]
  const g = given[open]
  const n = asked.length
  const left = leftFrom(asked, given, open)
  const last = left.length === 0
  const decides = last && given.every((x) => x.skipped)
  const locked = busy || g.skipped
  const { lead, detail } = splitQuestion(q.question)
  const give = (next: Given) => onGive(given.map((x, i) => (i === open ? next : x)))
  const goOn = () => {
    if (!last) {
      setOpen(left[0])
      return setTurned((t) => t + 1)
    }
    if (busy || held || !said(q, g)) return
    if (decides) onLeave()
    else onSend(answersOfAll(asked, given))
  }
  const type = q.multiple ? 'checkbox' : 'radio'
  const options = q.options ?? []
  const own = (
    <Input
      className="cp-qs-own"
      aria-label="Your own answer"
      placeholder="Type your own answer"
      autoComplete="off"
      autoFocus={options.length > 0 && pointer.current}
      value={g.text}
      disabled={locked}
      onChange={(text) => give({ ...g, text })}
      onKeyDown={(e) => {
        if (e.key !== 'Enter' || e.nativeEvent.isComposing) return
        e.preventDefault()
        goOn()
      }}
    />
  )
  return (
    <div className="cp-qs">
      <div className="cp-qs-in">
        <nav aria-label="Questions" className={n > 3 ? 'is-many' : undefined}>
          {asked.map((x, i) => {
            const answer = said(x, given[i])
            return (
              // Two may have the same name.
              <button key={`${i}:${x.header}`} type="button" aria-current={i === open ? 'step' : undefined} aria-label={`Question ${i + 1} of ${n}, ${x.header}, ${answer ? `answered: ${answer}` : 'not answered'}`} onClick={() => setOpen(i)}>
                <span className={`cp-qs-n ${given[i].skipped ? 'is-skipped' : answer ? 'is-done' : ''}`}>{given[i].skipped ? '–' : answer ? <Check size={16} /> : i + 1}</span>
                <span className="cp-qs-h">
                  <span>{x.header}</span>
                  {answer && <span className="cp-qs-said">{answer}</span>}
                </span>
              </button>
            )
          })}
        </nav>
        <div className="cp-qs-q">
          <fieldset key={open} onPointerDown={() => (pointer.current = true)} onKeyDown={() => (pointer.current = false)}>
            <legend>
              <span className="cp-qs-eye">{`Question ${open + 1} of ${n} · ${kindWords(q, g)}`}</span>
              <span className="cp-qs-t" ref={title} tabIndex={-1}>
                {lead}
              </span>
            </legend>
            {detail && <p className="cp-qs-d">{detail}</p>}
            {options.map((o) => (
              <label key={o.label} className="cp-qs-o">
                <input type={type} name={id} checked={g.picked.includes(o.label)} disabled={locked} onChange={() => give(pick(q, g, o.label))} />
                <span>
                  <b>{o.label}</b>
                  {o.description && <span>{o.description}</span>}
                </span>
              </label>
            ))}
            {options.length > 0 && q.free_text !== false && (
              <label className="cp-qs-o">
                <input type={type} name={id} checked={g.own} disabled={locked} onChange={() => give(pickOwn(q, g))} />
                <span>
                  <b>Something else</b>
                  {!g.own && <span>Write your own answer</span>}
                </span>
              </label>
            )}
            {(g.own || options.length === 0) && own}
          </fieldset>
          <div className="cp-qs-a">
            <Button variant="ghost" size="sm" aria-pressed={g.skipped} disabled={busy} onClick={() => give({ ...g, skipped: !g.skipped })}>
              {g.skipped ? 'Answer instead' : 'Skip'}
            </Button>
            <Button acts={last} variant="primary" size="sm" disabled={last && (busy || !said(q, g))} onClick={goOn}>
              {busy && <LoaderCircle size={16} className="iii-ui-spin" />}
              {!last ? 'Next' : busy ? 'Sending…' : decides ? 'Let the agent decide' : `Send ${n} answers`}
            </Button>
          </div>
          {refused && (
            <p className="cp-qs-bad" role="alert">
              {refused} Your answers are still here.
            </p>
          )}
        </div>
      </div>
    </div>
  )
}
