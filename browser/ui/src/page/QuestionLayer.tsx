import type { ExtensionIii } from '@iii-dev/console-ui'
import { useId, useLayoutEffect, useRef, useState } from 'react'
import { type Question, watchQuestions } from '../lib/questions'
import { FileChoice } from './FileChoice'
import { QuestionCard } from './QuestionCard'

export function QuestionLayer({ iii, sessionId }: { iii: ExtensionIii; sessionId: string }) {
  const handler = `iii::browser-ui::asks::${useId().replace(/[^a-zA-Z0-9]/g, '')}`
  const [question, setQuestion] = useState<Question | null>(null)
  useLayoutEffect(() => watchQuestions(iii, sessionId, handler, setQuestion), [iii, sessionId, handler])

  const layer = useRef<HTMLDivElement>(null)
  const back = useRef<HTMLElement | null>(null)
  const [announce, setAnnounce] = useState(false)
  const key = question?.key
  useLayoutEffect(() => {
    const here = layer.current
    const pane = here?.closest('.br-ui-browser')
    const picture = pane?.querySelector<HTMLElement>('.br-ui-vp')
    if (!here || !pane || !picture) return
    const active = document.activeElement
    const elsewhere = active && active !== document.body && !here.contains(active)
    // A prompt closed elsewhere while this person was typing. Leave the
    // next keys here until they choose a new field or Tab away.
    if (active === here) {
      back.current = null
      setAnnounce(true)
      picture.inert = !!key
      return () => {
        picture.inert = false
      }
    }
    if (!key) {
      if (!elsewhere) back.current?.focus({ preventScroll: true })
      back.current = null
      return
    }
    // Leave a person typing in the chat or the address bar alone.
    const typing = elsewhere && (!pane.contains(active) || active.matches('input,textarea,select,[contenteditable]'))
    setAnnounce(!!typing)
    if (!typing) {
      if (elsewhere && active instanceof HTMLElement) back.current = active
      back.current ??= picture
      here.querySelector<HTMLElement>('[data-first]')?.focus({ preventScroll: true })
    }
    picture.inert = true
    return () => {
      picture.inert = false
    }
  }, [key])

  return (
    <div ref={layer} tabIndex={-1} className={question ? 'br-ui-ask is-covering' : 'br-ui-ask'}>
      <span role="status" className="br-ui-visually-hidden">
        {announce && question ? `${question.ask.site || 'The page'} is waiting for an answer.` : ''}
      </span>
      {question ? (
        question.ask.kind === 'file' ? (
          <FileChoice key={key} question={question} />
        ) : (
          <QuestionCard key={key} question={question} />
        )
      ) : null}
    </div>
  )
}
