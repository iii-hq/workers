/** A question in a conversation: it is answered by pressing, and says who chose what. */

import { CircleCheck, Minus, Plus } from '@iii-workers/icons'
import { type CSSProperties, type ReactNode, type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { between, isLong, MOST, type Press, pressed } from './answers'
import type { Message, PersonRef, Question } from './api'
import { figureOf, hueOfOption, settled, standing } from './ask'
import { Figure, tallOf } from './figure'
import { useScreen } from './screen'
import { shortNames } from './short'
import { firstName } from './telling'

/** Its number stands large on it. Without one, its words do. */
export function Big({ of: option }: { of: string }) {
  const figure = figureOf(option)
  return figure === null ? null : (
    <span aria-hidden className="tc-option__big" style={{ '--tc-letters': figure.length } as CSSProperties}>
      {figure}
    </span>
  )
}

/** The tiles of a question, in one row unless their words are long. */
export function Options({
  options,
  label,
  adds,
  children,
}: {
  options: readonly string[]
  label: string
  /** There is a place to add one beside them. */
  adds?: boolean
  children: ReactNode
}) {
  const all = options.length + (adds ? 1 : 0)
  return (
    <fieldset
      aria-label={label}
      className="tc-options"
      data-long={options.some(isLong) ? '' : undefined}
      data-many={options.length > 3 ? '' : undefined}
      data-rows={all > 4 ? '' : undefined}
      style={{ '--tc-columns': all, '--tc-in-row': Math.min(4, Math.ceil(all / 2)) } as CSSProperties}
    >
      {children}
    </fieldset>
  )
}

/** The presses that the worker did not answer yet stand on the question at once. */
function useAnswers(message: Message, question: Question) {
  const { model, me, act } = useScreen()
  const [presses, setPresses] = useState<readonly Press[]>([])
  const shown = me ? presses.reduce((q, press) => pressed(q, me, press), question) : question
  const press = async (one: Press) => {
    setPresses((all) => [...all, one])
    await act(() => model.answer(message, one))
    setPresses((all) => all.filter((other) => other !== one))
  }
  return { shown, press }
}

export function QuestionCard({ message, canWrite }: { message: Message; canWrite: boolean }) {
  return message.ask ? <Card canWrite={canWrite} message={message} question={message.ask} /> : null
}

function Card({ message, question, canWrite }: { message: Message; question: Question; canWrite: boolean }) {
  const { me, people } = useScreen()
  const { shown, press } = useAnswers(message, question)
  const [last, setLast] = useState(1)
  /** The whole card goes, and not one choice of it. Known before the parts of it are told that they go. */
  const goes = useRef(false)
  useLayoutEffect(() => {
    goes.current = false
    return () => {
      goes.current = true
    }
  }, [])
  const short = (p: PersonRef) =>
    p.name === me?.name ? 'you' : (shortNames(people).get(p.name) ?? firstName(p.display_name))
  // One that is not there yet for the others is answered by nobody.
  const can = canWrite && message.seq > 0
  const mine = shown.options.flatMap((option, at) => (option.mine ? [{ ...option, at }] : []))
  return (
    <section aria-label="Something to answer" className="tc-plate tc-poll">
      <h3 className="tc-poll__question" dir="auto">
        {shown.question}
      </h3>
      <Options label={shown.question} options={shown.options.map((option) => option.text)}>
        {shown.options.map((option, at) => {
          const names = option.people.map(short)
          const chose = names.join(', ')
          return (
            <div className="tc-option-cell" key={at}>
              <button
                aria-label={[option.text, shown.count && `${option.total} of them`, chose || 'nobody']
                  .filter(Boolean)
                  .join(', ')}
                aria-pressed={option.mine}
                className="tc-option"
                data-hue={hueOfOption(option.text, at)}
                data-words={figureOf(option.text) === null ? '' : undefined}
                disabled={!can}
                onClick={() =>
                  void press({ option: at, on: !option.mine, ...(shown.count && !option.mine ? { number: last } : {}) })
                }
                type="button"
              >
                <Big of={option.text} />
                <span className="tc-option__label">
                  <span dir="auto">{option.text}</span>
                  {shown.count && option.total > 0 ? <span className="tc-option__sum">{option.total}</span> : null}
                  <span aria-hidden className="tc-crew">
                    {option.people.slice(0, 5).map((p, i) => (
                      <Figure key={p.name} tall={tallOf(p.name, i)} />
                    ))}
                  </span>
                </span>
              </button>
              <span aria-hidden className="tc-option-cell__names" title={chose ? capital(chose) : undefined}>
                {chose ? capital(chose) : shown.answered > 0 ? 'Nobody' : ''}
              </span>
            </div>
          )
        })}
      </Options>
      {shown.count && can
        ? mine.map((option) => (
            <HowMany
              cardGoes={goes}
              key={option.at}
              label={shown.several ? option.text : 'How many?'}
              onNumber={(number) => {
                setLast(number)
                void press({ option: option.at, on: true, number })
              }}
              value={option.my_number ?? 1}
            />
          ))
        : null}
      <p className="tc-poll__foot" role="status">
        {settled(shown) ? <CircleCheck size={16} /> : null}
        <span>{standing(shown, short)}</span>
      </p>
    </section>
  )
}

const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1)

/** How long the number rests before it is said: whoever presses "+" ten times means one number. */
const RESTS = 450

/** How many of what was chosen. */
function HowMany({
  label,
  value,
  cardGoes,
  onNumber,
}: {
  label: string
  value: number
  cardGoes: RefObject<boolean>
  onNumber: (number: number) => void
}) {
  const [typed, setTyped] = useState<string | null>(null)
  const says = useRef(onNumber)
  says.current = onNumber
  const next = useRef<{ number: number; timer: ReturnType<typeof setTimeout> } | null>(null)
  const say = () => {
    if (!next.current) return
    clearTimeout(next.current.timer)
    const { number } = next.current
    next.current = null
    setTyped(null)
    says.current(number)
  }
  const put = (words: string) => {
    setTyped(words)
    if (next.current) clearTimeout(next.current.timer)
    next.current = null
    if (!/\d/.test(words)) return
    next.current = { number: between(Number(words)), timer: setTimeout(say, RESTS) }
  }
  // Whoever leaves the conversation at once has said it, too. Whoever took the choice back, or chose another, has not.
  useEffect(
    () => () => {
      if (cardGoes.current) say()
      else clearTimeout(next.current?.timer)
    },
    [cardGoes],
  )
  const now = typed ?? String(value)
  const number = between(Number(now))
  return (
    <div className="tc-poll__many">
      <span>{label}</span>
      <span className="tc-stepper">
        <button aria-label="Fewer" disabled={number <= 1} onClick={() => put(String(number - 1))} type="button">
          <Minus size={16} />
        </button>
        <input
          aria-label="How many"
          inputMode="numeric"
          onBlur={() => (next.current ? say() : setTyped(null))}
          onChange={(e) => put(e.target.value.replace(/\D/g, '').slice(0, 3))}
          onFocus={(e) => e.target.select()}
          onKeyDown={(e) => {
            if (e.key === 'Enter') say()
            if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
            e.preventDefault()
            put(String(between(number + (e.key === 'ArrowUp' ? 1 : -1))))
          }}
          value={now}
        />
        <button aria-label="More" disabled={number >= MOST} onClick={() => put(String(number + 1))} type="button">
          <Plus size={16} />
        </button>
      </span>
    </div>
  )
}
