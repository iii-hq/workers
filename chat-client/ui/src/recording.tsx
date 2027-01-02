/** The field while somebody speaks: the wave, the words as they are heard, and what becomes of it. */

import { uiClasses } from '@iii-dev/console-ui'
import { ArrowUp, CircleAlert, LoaderCircle, Mic, Trash2 } from '@iii-workers/icons'
import { type ReactNode, useEffect, useId, useRef, useState } from 'react'
import { noMicrophone } from './microphone'
import { clock } from './pcm'
import { MOST_SECONDS, type Recorder, type Take, type Talk } from './recorder'

const DRAWN = 64
const DRAWN_NARROW = 34
/** Shortly before the end one is told how much is left. */
const SOON = 30

export function MicrophoneButton({ onPress }: { onPress: () => void }) {
  return (
    <button aria-label="Talk" className="tc-tool" onClick={onPress} title={noMicrophone() ?? 'Talk'} type="button">
      <Mic size={18} />
    </button>
  )
}

export function RecordingField({
  take,
  recorder,
  place,
  narrow,
  onUse,
  children,
}: {
  take: Take
  recorder: Recorder
  place: string
  narrow: boolean
  onUse: () => void
  /** What else is said of what goes. */
  children?: ReactNode
}) {
  const box = useRef<HTMLDivElement>(null)
  const use = useRef<HTMLButtonElement>(null)
  const said = useRef<HTMLDivElement>(null)
  const { stage, as, bars, words, deaf, ask, note, seconds } = take
  const why = useId()
  const [agrees, setAgrees] = useState(false)
  const ends = stage === 'ends'
  const ready = stage === 'records' || stage === 'kept'

  // The keys work at once: Enter uses it, Escape throws it away. The words come, and nothing is to be typed. The same
  // once a question of it was answered: its button is gone then.
  const asks = ask !== null
  useEffect(() => {
    if (ready) use.current?.focus()
  }, [ready, asks])
  // Some browsers give a pressed button no focus: Escape would then go to whatever is behind.
  useEffect(() => {
    const press = (e: KeyboardEvent) => {
      const { target } = e
      const here = target === document.body || (target instanceof Node && box.current?.contains(target))
      if (e.key !== 'Escape' || !here || e.defaultPrevented) return
      e.preventDefault()
      e.stopPropagation()
      recorder.throwAway(place)
    }
    document.addEventListener('keydown', press, true)
    return () => document.removeEventListener('keydown', press, true)
  }, [recorder, place])
  useEffect(() => {
    if (said.current) said.current.scrollTop = said.current.scrollHeight
  }, [words])

  const many = narrow ? DRAWN_NARROW : DRAWN
  const shown = bars.slice(-many)
  const left = Math.ceil(MOST_SECONDS - seconds)
  return (
    <div className="tc-rec" data-stage={stage} ref={box}>
      <div aria-hidden className="tc-rec__wave">
        {Array.from({ length: many }, (_, i) => {
          const bar = shown[i - (many - shown.length)]
          return <i data-none={bar === undefined ? '' : undefined} key={i} style={{ height: 4 + (bar ?? 0) * 34 }} />
        })}
      </div>
      <div className="tc-rec__said" ref={said}>
        {words ? (
          <p dir="auto">
            <span className="tc-unseen">Heard so far: </span>
            {words}
          </p>
        ) : null}
        {note ? <p className="tc-rec__note">{note}</p> : null}
        {ask ? (
          <p className="tc-rec__note tc-rec__ask">
            <span id={why}>To write the words down, the sound goes to {ask.name}.</span>
            <button
              className="tc-line__act"
              disabled={agrees || ends}
              onClick={async () => {
                setAgrees(true)
                await recorder.agree(place)
                setAgrees(false)
              }}
              type="button"
            >
              Let it
            </button>
          </p>
        ) : deaf ? (
          <p className="tc-rec__note">Your words are not written down. {deaf}</p>
        ) : null}
      </div>
      <p className="tc-unseen" role="status">
        {stage === 'opens'
          ? 'Waiting for the microphone'
          : stage === 'records'
            ? 'Recording. Enter uses it, Escape throws it away.'
            : ends
              ? 'One moment'
              : note || 'The recording is over'}
      </p>
      {children}
      <div className="tc-composer__bar">
        <button
          aria-label="Throw it away"
          className="tc-tool"
          disabled={ends}
          onClick={() => recorder.throwAway(place)}
          title="Throw it away"
          type="button"
        >
          <Trash2 size={18} />
        </button>
        <span aria-hidden className="tc-rec__dot" />
        <time className="tc-rec__time">{clock(seconds)}</time>
        <span className="tc-composer__hint">
          {stage === 'records' && left <= SOON ? `${left} s left` : ends && as === 'words' ? 'Writing it down' : null}
        </span>
        {deaf ? null : (
          <fieldset aria-label="Send it as" className="tc-switches" disabled={ends}>
            <button aria-pressed={as === 'voice'} onClick={() => recorder.as(place, 'voice')} type="button">
              Voice
            </button>
            <button
              aria-describedby={ask ? why : undefined}
              aria-disabled={asks || undefined}
              aria-pressed={as === 'words'}
              onClick={() => recorder.as(place, 'words')}
              title={ask ? `First let the sound go to ${ask.name}` : undefined}
              type="button"
            >
              Words
            </button>
          </fieldset>
        )}
        <button
          aria-busy={ends || undefined}
          aria-label={as === 'voice' ? 'Send it' : 'Use the words'}
          className="tc-tool tc-tool--send"
          disabled={!ready}
          onClick={onUse}
          ref={use}
          title={as === 'voice' ? 'Send it' : 'Use the words'}
          type="button"
        >
          {ends ? <LoaderCircle className={uiClasses.spin} size={18} /> : <ArrowUp size={18} />}
        </button>
      </div>
    </div>
  )
}

/** Over the field: what went wrong with it, or that it can still come back. */
export function TalkLine({ talk, recorder, place }: { talk: Talk; recorder: Recorder; place: string }) {
  if (talk.wrong)
    return (
      <p className="tc-line" data-warn role="alert">
        <CircleAlert size={16} />
        <span>{talk.wrong}</span>
      </p>
    )
  if (!talk.thrown) return null
  return (
    <p className="tc-line" role="status">
      <Trash2 size={16} />
      <span>The recording is thrown away</span>
      <button className="tc-line__act" onClick={() => recorder.bringBack(place)} type="button">
        Bring it back
      </button>
    </p>
  )
}
