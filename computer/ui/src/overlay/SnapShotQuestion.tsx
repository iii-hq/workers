import { Button, Card, IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { type Choice, openQuestions, type Question, subscribeQuestions } from '../lib/question'
import type { Picture } from '../lib/receivers'

/** The second click of a double click must not answer the next question. */
const SETTLED_MS = 500

function usePictureUrl({ bytes, mime }: Picture): string | undefined {
  const [url, setUrl] = useState<string>()
  useEffect(() => {
    const made = URL.createObjectURL(new Blob([bytes], { type: mime }))
    setUrl(made)
    return () => URL.revokeObjectURL(made)
  }, [bytes, mime])
  return url
}

function Ask({ question, more }: { question: Question; more: number }) {
  const { picture, receivers, busy, problem } = question
  const url = usePictureUrl(picture)
  const [since] = useState(() => performance.now())
  const choose = (choice: Choice) => {
    if (performance.now() - since >= SETTLED_MS) question.choose(choice)
  }
  const of = [picture.app, picture.title].filter(Boolean).join(' – ') || 'a window'
  return (
    <Card role="group" aria-label="Where should this SnapShot go?" className="cp-ui-snap-card">
      <div className="cp-ui-snap-head">
        <p className="cp-ui-snap-title">Where should this SnapShot go?</p>
        <IconButton label="Discard this SnapShot" aria-disabled={busy} onClick={() => choose('away')}>
          <X size={16} aria-hidden />
        </IconButton>
      </div>
      {url ? <img className="cp-ui-snap-picture" src={url} alt={`SnapShot of ${of}`} /> : null}
      <p className="cp-ui-snap-of">
        {of}
        {picture.text ? ', with the text of the window' : ''}
        {more > 0 ? `. ${more} more after this one` : ''}
      </p>
      {problem ? <p className="cp-ui-snap-problem">{problem}</p> : null}
      {busy ? <p className="cp-ui-snap-problem">Sending…</p> : null}
      <div className="cp-ui-snap-choices">
        <Button size="sm" aria-disabled={busy} onClick={() => choose('chat')}>
          Into the chat
        </Button>
        {receivers.map((receiver) => (
          <Button
            key={`${receiver.namespace ?? ''}/${receiver.functionId}`}
            size="sm"
            variant="secondary"
            aria-disabled={busy}
            onClick={() => choose(receiver)}
          >
            Send to {receiver.title} (worker {receiver.worker})
          </Button>
        ))}
      </div>
    </Card>
  )
}

/** On the page that has a SnapShot, while a worker would take it too: one question after the other. */
export function SnapShotQuestion() {
  const questions = useSyncExternalStore(subscribeQuestions, openQuestions)
  const [first] = questions
  // Always there, so that a screen reader says what appears in it.
  return (
    <div data-iii-ui="computer" className="cp-ui-snap" aria-live="polite">
      {first ? <Ask key={first.id} question={first} more={questions.length - 1} /> : null}
    </div>
  )
}
