import { Button, Card } from '@iii-dev/console-ui'
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { type ReactNode, type RefObject, useId, useLayoutEffect, useRef, useState } from 'react'
import type { Answer, Ask, Question } from '../lib/questions'
import { UNREAD_MS } from './HandoffBar'

const titles = {
  alert: 'says',
  confirm: 'asks',
  prompt: 'asks',
  leave: '– Leave this page?',
  list: '– Choose from the list',
  date: '– Choose a date or time',
  color: '– Choose a colour',
  file: '– Choose files',
}

export function QuestionFrame({
  question,
  children,
  buttons,
  error,
  onSubmit,
  onEscape,
}: {
  question: Question
  children?: ReactNode
  buttons: ReactNode
  error: string | null
  onSubmit: () => void
  onEscape: () => void
}) {
  const id = useId()
  const { ask, paused } = question
  const urgent = ['alert', 'confirm', 'prompt', 'leave'].includes(ask.kind)
  const shownAt = useRef(0)
  useLayoutEffect(() => {
    shownAt.current = Date.now()
  }, [])
  const unread = () => Date.now() - shownAt.current < UNREAD_MS
  return (
    <Card
      className="br-ui-ask-card"
      role={urgent ? 'alertdialog' : 'dialog'}
      aria-labelledby={`${id}-title`}
      aria-describedby={`${id}-body`}
      onClickCapture={(event) => {
        // A double click must not answer the next question too.
        if (unread() && (event.target as Element).closest('button')) {
          event.preventDefault()
          event.stopPropagation()
        }
      }}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return
        if (event.repeat && (event.key === 'Enter' || (event.key === ' ' && event.target instanceof HTMLButtonElement))) {
          event.preventDefault()
        }
        if (event.key !== 'Escape') return
        event.preventDefault()
        event.stopPropagation()
        if (!event.repeat && !unread()) onEscape()
      }}
    >
      <form
        className="br-ui-ask-form"
        autoComplete="off"
        onSubmit={(event) => {
          event.preventDefault()
          if (!paused && !unread()) onSubmit()
        }}
      >
        <h2 id={`${id}-title`} className="br-ui-ask-title">
          <bdi>{ask.site || 'This page'}</bdi> {titles[ask.kind]}
        </h2>
        <p id={`${id}-body`} className="br-ui-ask-body" dir="auto">
          {ask.message || ask.label || (ask.kind === 'leave' ? 'Changes you made may not be saved.' : '')}
        </p>
        {children}
        {paused ? <span role="status">Reconnecting…</span> : null}
        {error ? (
          <p role="alert" className={uiClasses.fieldError}>
            {error}
          </p>
        ) : null}
        <div className="br-ui-ask-buttons">{buttons}</div>
      </form>
    </Card>
  )
}

function Choices({ ask, field }: { ask: Ask; field: RefObject<HTMLSelectElement | null> }) {
  const options = ask.options ?? []
  const selected = options.filter((item) => item.selected).map((item) => String(item.i))
  return (
    <select
      ref={field}
      className="br-ui-ask-input"
      aria-label={ask.label || 'Choose from the list'}
      multiple={ask.multiple}
      defaultValue={ask.multiple ? selected : (selected[0] ?? '')}
      required={!ask.multiple}
      data-first
    >
      {!ask.multiple && !selected.length ? (
        <option value="" disabled>
          Choose an option
        </option>
      ) : null}
      {options.map((item) => (
        <option key={item.i} value={item.i} disabled={item.disabled}>
          {item.group ? `${item.group} — ${item.text}` : item.text}
        </option>
      ))}
    </select>
  )
}

export function QuestionCard({ question }: { question: Question }) {
  const { ask } = question
  const { kind } = ask
  const value = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLSelectElement>(null)
  const suggestions = useId()
  const empty = kind === 'color' ? '#000000' : ''
  const answered = useRef(false)
  const [sending, setSending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const input = kind === 'prompt' || kind === 'date' || kind === 'color'
  const disabled = sending || question.paused
  useLayoutEffect(() => {
    const field = value.current
    if (!field) return
    field.value = ask.secret_value || empty
    return () => {
      if (kind === 'prompt' && !answered.current && field === document.activeElement && field.value) {
        field.closest<HTMLElement>('.br-ui-ask')?.focus({ preventScroll: true })
      }
      field.value = empty
    }
  }, [ask.secret_value, kind, empty])

  async function send(answer: Answer) {
    if (disabled) return
    // Keep what the person typed only in the field and the outgoing call.
    const typed = value.current?.value ?? empty
    if (value.current) value.current.value = empty
    answered.current = true
    setSending(true)
    setError(null)
    try {
      await question.answer(answer)
    } catch {
      answered.current = false
      if (value.current) value.current.value = typed
      setError('The answer didn’t get through. Try again.')
    } finally {
      setSending(false)
    }
  }

  const cancel = () => void send({ ok: kind === 'alert' })
  function accept() {
    if (list.current) {
      const picked = Array.from(list.current.selectedOptions, (option) => Number(option.value))
      void send({ ok: true, picked })
    } else if (value.current) {
      void send({ ok: true, value: value.current.value })
    } else {
      void send({ ok: true })
    }
  }

  return (
    <QuestionFrame
      question={question}
      error={error}
      onSubmit={accept}
      onEscape={cancel}
      buttons={
        <>
          {ask.often ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={disabled}
              onClick={() => void send({ ok: false, again: false })}
            >
              Stop these messages
            </Button>
          ) : null}
          {kind !== 'alert' ? (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={disabled}
              data-first={(!input && kind !== 'list') || undefined}
              onClick={cancel}
            >
              {kind === 'leave' ? 'Stay' : 'Cancel'}
            </Button>
          ) : null}
          <Button
            type="submit"
            variant={kind === 'leave' ? 'destructive' : 'primary'}
            size="sm"
            disabled={disabled}
            data-first={kind === 'alert' || undefined}
          >
            {kind === 'leave' ? 'Leave' : 'OK'}
          </Button>
        </>
      }
    >
      {kind === 'list' ? <Choices ask={ask} field={list} /> : null}
      {input ? (
        <input
          ref={value}
          className="br-ui-ask-input"
          aria-label={ask.label || 'Your answer'}
          type={kind === 'date' ? (ask.type ?? 'date') : kind === 'color' ? 'color' : 'text'}
          min={ask.min}
          max={ask.max}
          step={ask.step}
          list={ask.suggestions?.length ? suggestions : undefined}
          readOnly={disabled}
          maxLength={20000}
          data-first
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          data-1p-ignore
          data-lpignore="true"
          data-bwignore
        />
      ) : null}
      {ask.suggestions?.length ? (
        <datalist id={suggestions}>
          {[...new Set(ask.suggestions)].map((colour) => (
            <option key={colour} value={colour} />
          ))}
        </datalist>
      ) : null}
    </QuestionFrame>
  )
}
