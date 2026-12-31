/** A message that somebody spoke: play, how loud it is from its beginning to its end, and its words. */

import { uiClasses } from '@iii-dev/console-ui'
import { LoaderCircle, Pause, Play } from '@iii-workers/icons'
import { type PointerEvent, useCallback, useEffect } from 'react'
import type { Message, VoiceMessage } from './api'
import { barsOf, clock } from './pcm'
import { player, usePlaying } from './player'
import { useScreen } from './screen'
import { content } from './transfer'

const DRAWN = 30
/** So far an arrow goes. */
const STEP = 5

export function Voice({ message, voice }: { message: Message; voice: VoiceMessage }) {
  const { model } = useScreen()
  const { file, seconds, words } = voice
  const { id } = message
  const now = usePlaying(id)
  useEffect(() => () => player.leave(id), [id])
  const load = useCallback(async () => {
    const blob = await content(model, id, file)
    // It came from somebody else: it is played as a sound, or not at all.
    return new Blob([blob], { type: file.mime.startsWith('audio/') ? file.mime : 'audio/wav' })
  }, [model, id, file])
  // Before it was sent there is nothing to ask the worker for.
  const waits = message.sending !== null && message.seq === 0
  const at = Math.min(now?.at ?? 0, seconds)
  const plays = now?.state === 'plays'
  const goTo = (to: number) => player.seek(id, Math.max(0, Math.min(seconds, to)), load)
  // Of one that does not say how loud it is, there is a line.
  const bars = voice.peaks.length > 0 ? barsOf(voice.peaks, DRAWN) : Array<number>(DRAWN).fill(0)
  const press = (e: PointerEvent<HTMLDivElement>) => {
    if (waits || (e.type === 'pointermove' && !e.currentTarget.hasPointerCapture(e.pointerId))) return
    if (e.type === 'pointerdown') e.currentTarget.setPointerCapture(e.pointerId)
    const { left, width } = e.currentTarget.getBoundingClientRect()
    goTo(((e.clientX - left) / width) * seconds)
  }
  return (
    <div className="tc-voice">
      <div className="tc-voice__row">
        <button
          aria-label={plays ? 'Pause' : 'Play the voice message'}
          className="tc-voice__play"
          disabled={waits}
          onClick={() => player.toggle(id, load)}
          title={waits ? 'It can be heard once it is sent' : plays ? 'Pause' : 'Play'}
          type="button"
        >
          {now?.state === 'loads' ? (
            <LoaderCircle className={uiClasses.spin} size={18} />
          ) : plays ? (
            <Pause size={18} />
          ) : (
            <Play size={18} />
          )}
        </button>
        <div
          aria-disabled={waits || undefined}
          aria-label="Where it is"
          aria-valuemax={seconds}
          aria-valuemin={0}
          aria-valuenow={Math.floor(at)}
          aria-valuetext={`${clock(at)} of ${clock(seconds)}`}
          className="tc-voice__wave"
          onKeyDown={(e) => {
            const to = {
              ArrowLeft: at - STEP,
              ArrowDown: at - STEP,
              ArrowRight: at + STEP,
              ArrowUp: at + STEP,
              Home: 0,
              End: seconds,
            }[e.key]
            if (to === undefined || waits) return
            e.preventDefault()
            goTo(to)
          }}
          onPointerDown={press}
          onPointerMove={press}
          role="slider"
          tabIndex={0}
        >
          {bars.map((bar, i) => (
            <i
              data-heard={at > 0 && i < (at / seconds) * bars.length ? '' : undefined}
              key={i}
              style={{ height: 5 + bar * 0.21 }}
            />
          ))}
        </div>
        <time className="tc-voice__time">{clock(plays || at > 0 ? at : seconds)}</time>
      </div>
      {now?.error ? (
        <p className="tc-voice__wrong" role="alert">
          {now.error}
        </p>
      ) : null}
      {words ? (
        <p className="tc-voice__words" dir="auto">
          {words}
        </p>
      ) : null}
    </div>
  )
}
