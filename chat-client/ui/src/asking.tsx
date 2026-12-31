/** A question in the field, before it is sent: offered for what is written, made, and changed in its place. */

import { IconButton } from '@iii-dev/console-ui'
import { Hash, PenLine, Plus, X } from '@iii-workers/icons'
import {
  type CSSProperties,
  type FocusEvent,
  type KeyboardEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { type Asking, changed, hueOfOption, MOST_OPTIONS, withOption, withoutOption } from './ask'
import { Figure } from './figure'
import { Big, Options } from './question'

const LONGEST_OPTION = 60
const LONGEST_QUESTION = 300
const NONE = 'None of these'

/** Under what is written: it names what there is to choose, so it can be pressed instead of answered in words. */
export function Offer({ asking, keys, onMake }: { asking: Asking; keys: boolean; onMake: () => void }) {
  return (
    <button
      aria-keyshortcuts={keys ? 'Tab' : undefined}
      className="tc-offer"
      onClick={onMake}
      // The caret stays where it is: whoever writes on is not disturbed.
      onMouseDown={(e) => e.preventDefault()}
      type="button"
    >
      <Figure tall={9} />
      <b>Make it something they can press</b>
      <span className="tc-offer__of">{asking.options.join(', ')}</span>
      {keys ? <kbd>Tab</kbd> : null}
    </button>
  )
}

/** The moment in which it is made. */
export function Making({ asking }: { asking: Asking }) {
  return (
    <div className="tc-making">
      <div aria-hidden className="tc-making__options">
        {asking.options.map((option, i) => (
          <span data-hue={hueOfOption(option, i)} key={i} style={{ '--tc-late': i } as CSSProperties}>
            <Figure late={i} tall={26} />
          </span>
        ))}
      </div>
      <b role="status">Making it</b>
    </div>
  )
}

/** Enter in a field of the card goes on to the next one: it neither sends the message nor breaks a line. */
const goesOn = (e: KeyboardEvent, next: () => void) => {
  if (e.key !== 'Enter' || e.nativeEvent.isComposing || e.metaKey || e.ctrlKey) return
  e.preventDefault()
  next()
}

export function AskingCard({
  asking,
  short,
  onChange,
  onDrop,
  onDone,
}: {
  asking: Asking
  /** There is room for one thing to press beside "Say what to change". */
  short: boolean
  onChange: (change: (asking: Asking) => Asking) => void
  onDrop: () => void
  /** On to the words that go with it. */
  onDone: () => void
}) {
  const id = useId()
  const card = useRef<HTMLElement>(null)
  const question = useRef<HTMLTextAreaElement>(null)
  /** The option that takes the focus once it is drawn. */
  const [goTo, setGoTo] = useState<number | null>(null)
  const { options, several, count } = asking
  const inputs = () => [...(card.current?.querySelectorAll<HTMLInputElement>('.tc-option input') ?? [])]

  useLayoutEffect(() => {
    if (goTo === null) return
    inputs()[goTo]?.focus()
    setGoTo(null)
  })
  useLayoutEffect(() => {
    const element = question.current
    if (!element) return
    element.style.height = 'auto'
    element.style.height = `${element.scrollHeight}px`
  }, [asking.question])
  // Made out of nothing: it begins with what is asked.
  useEffect(() => {
    if (question.current?.value === '') question.current.focus()
  }, [])

  const rename = (at: number, words: string) =>
    onChange((a) => ({ ...a, options: a.options.map((option, i) => (i === at ? words : option)) }))
  const takeOut = (at: number) => {
    onChange((a) => withoutOption(a, at))
    setGoTo(Math.max(0, at - 1))
  }
  /**
   * One that was added and left empty was not meant. On the way from its words to its own X it is not left: both of them
   * would take one out.
   */
  const leave = (at: number) => (e: FocusEvent) => {
    if (options[at].trim() || options.length <= 2) return
    if (!e.currentTarget.closest('.tc-option')?.contains(e.relatedTarget)) onChange((a) => withoutOption(a, at))
  }
  const same = (at: number) =>
    options.some((o, i) => i !== at && o.trim() !== '' && o.trim().toLowerCase() === options[at].trim().toLowerCase())
  return (
    <>
      <section aria-label="What they can press" className="tc-field-card" ref={card}>
        <div className="tc-plate tc-poll">
          <textarea
            aria-label="Question"
            className="tc-poll__question"
            dir="auto"
            maxLength={LONGEST_QUESTION}
            onChange={(e) => onChange((a) => ({ ...a, question: e.target.value.replace(/\n/g, ' ') }))}
            onKeyDown={(e) => goesOn(e, () => inputs()[0]?.focus())}
            placeholder="What do you ask?"
            ref={question}
            rows={1}
            value={asking.question}
          />
          <Options adds={options.length < MOST_OPTIONS} label="Choices" options={options}>
            {options.map((option, at) => (
              <div className="tc-option" data-hue={hueOfOption(option, at)} key={at}>
                <Big of={option} />
                <span className="tc-option__label">
                  <input
                    aria-invalid={same(at) || undefined}
                    aria-label={`Choice ${at + 1}`}
                    dir="auto"
                    maxLength={LONGEST_OPTION}
                    onBlur={leave(at)}
                    onChange={(e) => rename(at, e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Backspace' && !option && options.length > 2) {
                        e.preventDefault()
                        takeOut(at)
                      } else goesOn(e, () => (at + 1 < options.length ? inputs()[at + 1]?.focus() : onDone()))
                    }}
                    title={same(at) ? 'This is there twice' : undefined}
                    value={option}
                  />
                </span>
                {options.length > 2 ? (
                  <button
                    aria-label={`Take ${option.trim() || 'this choice'} out`}
                    className="tc-option__out"
                    onBlur={leave(at)}
                    onClick={() => takeOut(at)}
                    // Some browsers give a pressed button no focus, and would say that the choice was left.
                    onMouseDown={(e) => e.preventDefault()}
                    title="Take it out"
                    type="button"
                  >
                    <X size={16} />
                  </button>
                ) : null}
              </div>
            ))}
            {options.length < MOST_OPTIONS ? (
              <button
                aria-label="Add a choice"
                className="tc-option-add"
                onClick={() => {
                  onChange((a) => (a.options.length < MOST_OPTIONS ? { ...a, options: [...a.options, ''] } : a))
                  setGoTo(options.length)
                }}
                title="Add a choice"
                type="button"
              >
                <Plus size={20} />
              </button>
            ) : null}
          </Options>
          <div className="tc-poll__set">
            <fieldset aria-label="How many each person can choose" className="tc-switches">
              <button aria-pressed={!several} onClick={() => onChange((a) => ({ ...a, several: false }))} type="button">
                One each
              </button>
              <button aria-pressed={several} onClick={() => onChange((a) => ({ ...a, several: true }))} type="button">
                Several
              </button>
            </fieldset>
            <button
              aria-pressed={count}
              className="tc-poll__count"
              onClick={() => onChange((a) => ({ ...a, count: !a.count }))}
              title="They say how many of it"
              type="button"
            >
              <Hash size={16} /> How many
            </button>
          </div>
        </div>
        <IconButton className="tc-field-card__out" label="Take the question out" onClick={onDrop} type="button">
          <X size={16} />
        </IconButton>
      </section>
      <Change asking={asking} id={id} onChange={onChange} short={short} />
    </>
  )
}

/** The same in words, or with what is changed most. */
function Change({
  id,
  asking,
  short,
  onChange,
}: {
  id: string
  asking: Asking
  short: boolean
  onChange: (change: (asking: Asking) => Asking) => void
}) {
  const [words, setWords] = useState('')
  const [why, setWhy] = useState(false)
  const full = asking.options.length >= MOST_OPTIONS
  const hasNone = asking.options.some((option) => option.trim().toLowerCase() === NONE.toLowerCase())
  const apply = () => {
    if (!words.trim()) return
    const next = changed(asking, words)
    setWhy(next === asking)
    if (next === asking) return
    onChange(() => next)
    setWords('')
  }
  return (
    <div className="tc-change">
      <span className="tc-change__field">
        <PenLine aria-hidden size={16} />
        <input
          aria-describedby={why ? `${id}-why` : undefined}
          aria-label="Say what to change"
          enterKeyHint="done"
          onChange={(e) => {
            setWords(e.target.value)
            setWhy(false)
          }}
          onKeyDown={(e) => goesOn(e, apply)}
          placeholder="Say what to change"
          value={words}
        />
      </span>
      <button onClick={() => onChange((a) => ({ ...a, several: !a.several }))} type="button">
        {asking.several ? 'One each' : 'Several each'}
      </button>
      {short ? null : (
        <>
          <button onClick={() => onChange((a) => ({ ...a, count: !a.count }))} type="button">
            {asking.count ? 'No number' : 'Ask how many'}
          </button>
          {full || hasNone ? null : (
            <button onClick={() => onChange((a) => withOption(a, NONE))} type="button">
              Add “{NONE}”
            </button>
          )}
        </>
      )}
      <p className="tc-change__why" id={`${id}-why`} role="status">
        {why
          ? full
            ? `There are ${MOST_OPTIONS} already, which is the most.`
            : 'That changed nothing. Try “add Tuesday”, “without Friday” or a new question.'
          : null}
      </p>
    </div>
  )
}
