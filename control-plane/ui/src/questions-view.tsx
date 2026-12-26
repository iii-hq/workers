/**
 * Several questions of one request, answered where they are seen: one at a time with all in view, and sent together. In a
 * place of 640 px or more they are a column with each answer under its name; in a narrower one, a bar over the open one.
 */

import { Input } from '@iii-dev/console-ui'
import { Check, CircleAlert } from '@iii-workers/icons'
import { useEffect, useId, useRef, useState } from 'react'
import { Button, useHeld } from './held'
import { answersOfAll, type Given, leftFrom, pick, pickOwn, said, splitQuestion, under, write } from './questions'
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
  const title = useRef<HTMLLegendElement>(null)
  const field = useRef<HTMLInputElement>(null)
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
  const detail = under(q, g)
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
  const other = options.length > 0
  const own = (
    <Input
      ref={field}
      className="cp-qs-own"
      aria-label={other ? 'Something else, your own answer' : 'Your own answer'}
      placeholder={other ? 'Something else' : 'Type your own answer'}
      autoComplete="off"
      value={g.text}
      disabled={locked}
      onChange={(text) => give(write(q, g, text))}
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
        <nav aria-label="Questions" className={n > 2 ? 'is-many' : undefined}>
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
          <fieldset key={open} className={g.skipped ? 'is-skipped' : undefined}>
            <legend className="cp-qs-t" ref={title} tabIndex={-1}>
              <span className="cp-qs-eye">{`Question ${open + 1} of ${n}. `}</span>
              {splitQuestion(q.question).lead}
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
            {!other
              ? own
              : q.free_text !== false && (
                  <div className="cp-qs-o">
                    {/* Pressed, it goes on to the words; the arrows stay among the choices. */}
                    <input type={type} name={id} aria-label="Something else" checked={g.own} disabled={locked} onChange={() => give(pickOwn(q, g))} onClick={(e) => e.detail > 0 && e.currentTarget.checked && field.current?.focus()} />
                    {own}
                  </div>
                )}
          </fieldset>
          {refused && (
            <p className="cp-qs-bad" role="alert">
              <CircleAlert size={16} />
              {refused}
            </p>
          )}
          <div className="cp-qs-a">
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => give({ ...g, skipped: !g.skipped })}>
              {g.skipped ? 'Answer instead' : 'Skip'}
            </Button>
            <Button acts={last} variant="primary" size="sm" disabled={last && (busy || !said(q, g))} onClick={goOn}>
              {!last ? 'Next' : busy ? 'Sending…' : decides ? 'Let the agent decide' : `Send ${n} answers`}
            </Button>
          </div>
        </div>
      </div>
    </div>
  )
}
