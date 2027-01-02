/**
 * What is read aloud, in the person's hand: pause, back to the word that is
 * heard, how loud, how fast, stop. It stands above the message box of the chat
 * that is read, and at the bottom of the screen while that chat is out of sight.
 * After T3 Code's `apps/web/src/components/chat/ReadAloudBar.tsx`, see
 * `THIRD_PARTY_NOTICES.md`.
 */

import { IconButton, type SessionTurnSummaryProps, type SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { ArrowDown, ArrowUp, Pause, Play, Square, Volume2 } from '@iii-workers/icons'
import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { isOnScreen } from '../lib/on-screen'
import { hasOwnVolume } from '../lib/playback'
import { changeReading, READING_SPEEDS, useReadingSettings } from '../lib/reading-settings'
import { OptionSelect } from '../ui/option-select'
import type { Reading } from './reading'

const IN_CHAT = 'voice-player-in-chat'
/** Another page or a dialog can cover the chat at any time, without a word to this one. */
const LOOK_MS = 400

/** `0.75` as people write it where they are: `0,75` in German. */
const speedLabel = (speed: number) => `${new Intl.NumberFormat().format(speed)}×`

/** `inChat`: beside the text, where the way back to the word leads. */
function Player({ reading, inChat = false }: { reading: Reading; inChat?: boolean }) {
  const { playback, lights } = reading
  const { phase } = useSyncExternalStore(playback.subscribe, playback.getState, playback.getState)
  const away = useSyncExternalStore(lights.subscribeAway, lights.getAway, () => null)
  const { speed, volume } = useReadingSettings()
  const paused = phase === 'paused'
  const volumeIsOurs = useMemo(hasOwnVolume, [])
  return (
    <div className="voice-player" role="toolbar" aria-label="Read aloud">
      <IconButton label={paused ? 'Go on reading' : 'Pause reading'} className="voice-player-button"
        disabled={phase === 'idle'} onClick={paused ? playback.resume : playback.pause}>
        {paused ? <Play size={16} /> : <Pause size={16} />}
      </IconButton>
      {/* Not announced: it would talk over what is read, at every clip. */}
      <span className="voice-player-state">
        {phase === 'loading' ? 'Preparing' : phase === 'idle' ? 'Waiting for more' : paused ? 'Paused' : 'Reading aloud'}
      </span>
      {inChat && away ? (
        <button type="button" className="voice-turn-action voice-player-away" aria-label="To the word" title="To the word" onClick={lights.goBack}>
          {away === 'above' ? <ArrowUp size={16} /> : <ArrowDown size={16} />}
          <span>To the word</span>
        </button>
      ) : null}
      {volumeIsOurs ? <label className="voice-player-volume" title="Volume">
        <Volume2 size={16} aria-hidden />
        <input type="range" min={0} max={1} step={0.05} value={volume} aria-label="Volume"
          onChange={(event) => changeReading({ volume: Number(event.target.value) })} />
      </label> : null}
      <OptionSelect aria-label="Speed" value={String(speed ?? 1)} onChange={(next) => changeReading({ speed: Number(next) })}
        options={READING_SPEEDS.map((value) => ({ value: String(value), label: speedLabel(value) }))} />
      <IconButton label="Stop reading aloud" className="voice-player-button" onClick={reading.stop}>
        <Square size={16} />
      </IconButton>
    </div>
  )
}

function useReadIn(reading: Reading): string | null {
  const { playback, reader } = reading
  const { phase } = useSyncExternalStore(playback.subscribe, playback.getState, playback.getState)
  return phase === 'idle' || phase === 'error' ? null : reader.now()?.session ?? null
}

export function playerInChat(reading: Reading): SessionTurnSummaryRegistration {
  function PlayerInChat({ sessionId, isStreaming }: SessionTurnSummaryProps) {
    const read = useReadIn(reading) === sessionId
    // The voice has caught up with an answer that is still written: Stop stays where it is.
    const now = reading.reader.now()
    const waits = isStreaming && now?.session === sessionId && !now.asked
      && reading.playback.getState().phase === 'idle'
    return read || waits ? <div className={IN_CHAT}><Player reading={reading} inChat /></div> : null
  }
  return { id: 'voice-player', render: PlayerInChat }
}

/** The same at the bottom of the screen, while the chat that is read can't be seen. */
export function PlayerElsewhere({ reading }: { reading: Reading }) {
  const active = useReadIn(reading) !== null
  const [needed, setNeeded] = useState(false)
  useEffect(() => {
    if (!active) return
    const look = () => setNeeded(!isOnScreen(`.${IN_CHAT}`))
    const timer = window.setInterval(look, LOOK_MS)
    return () => {
      window.clearInterval(timer)
      setNeeded(false)
    }
  }, [active])
  return active && needed ? <div className="voice-said-bar voice-player-elsewhere"><Player reading={reading} /></div> : null
}
