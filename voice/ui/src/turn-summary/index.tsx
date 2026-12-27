/**
 * Read the last assistant reply in this browser, never on the worker's host.
 * The row only shows when `tts.chat_controls` is on (off by default: most
 * people dictate far more than they listen, and the composer footer is
 * theirs); the voice page keeps read-aloud regardless. The word that is heard
 * lights up in the chat, and a click on another word reads on from there
 * (`../read`).
 */

import type { Host, SessionTurnSummaryProps, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Volume2 } from '@iii-workers/icons'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { doctor } from '../lib/client'
import type { PlaybackState } from '../lib/playback'
import { fetchSpokenReply, selectedChatText, subscribeAutoReplies, type SpokenReply } from '../lib/voice-chat'
import { replyId } from '../read/reader'
import type { Reading } from '../read/reading'
import { entryElements, selectionPlace } from '../read/shown'

const IDLE: PlaybackState = { phase: 'idle' }

export function createVoiceTurnSummary(host: Host, reading: Reading): SessionTurnSummaryRegistration {
  const { playback, reader } = reading
  const onStop = reader.stop

  function VoiceTurnSummary({ sessionId, isStreaming }: SessionTurnSummaryProps) {
    // Hidden until the worker says otherwise. Workers before 0.2 do not
    // report the flag; they always showed the row.
    const [shown, setShown] = useState(false)
    useEffect(() => {
      let cancelled = false
      doctor(host.iii)
        .then((res) => {
          if (!cancelled) setShown(res.chat_controls ?? true)
        })
        .catch(() => {
          if (!cancelled) setShown(false)
        })
      return () => {
        cancelled = true
      }
    }, [])
    const state = useSyncExternalStore(playback.subscribe, playback.getState, playback.getState)
    // One reading for the whole page: this row shows the one of its chat.
    const now = reader.now()
    const speakState = now?.session === sessionId ? state : IDLE
    const [lastReply, setLastReply] = useState<SpokenReply | null>(null)
    const [selected, setSelected] = useState('')
    const [autoSession, setAutoSession] = useState<string | null>(null)
    const [autoError, setAutoError] = useState<string | null>(null)
    const autoRead = autoSession === sessionId
    // Stop was pressed, or somebody asked for something else to be read, here or in another chat.
    const stops = useRef(reading.stops)
    const takenOver = autoRead && (reading.stops !== stops.current || (now !== null && (now.asked || now.session !== sessionId)))
    useEffect(() => { if (takenOver) setAutoSession(null) }, [takenOver])
    const replyRef = useRef(lastReply)
    replyRef.current = lastReply
    const hasReply = lastReply !== null

    useEffect(() => {
      setSelected('')
      setAutoSession(null)
      setAutoError(null)
      setLastReply(null)
      const update = () => setSelected(selectedChatText(window.getSelection(), sessionId))
      document.addEventListener('selectionchange', update)
      return () => document.removeEventListener('selectionchange', update)
    }, [sessionId])

    useEffect(() => {
      if (!autoRead) return
      try {
        return subscribeAutoReplies(host.iii, sessionId, {
          initialReplyId: replyRef.current?.id,
          readReply: (turnId) => fetchSpokenReply(host.iii, sessionId, turnId),
          // Only what is read here: another chat may be heard meanwhile.
          onStarted: () => reading.leave(sessionId),
          streaming: {
            prepare: (text, complete) => host.iii.call('voice::speech::prepare', { text, complete }),
            onText: (id, text, limit) => reader.grow({ id, session: sessionId, elements: () => entryElements(sessionId, id), asked: false }, text, limit),
            onChunk: (text) => reader.next(text),
          },
          onReply: setLastReply,
          onError: (error) => { setAutoError(errorMessage(error)); setAutoSession(null); reading.leave(sessionId) },
        })
      } catch (error) {
        setAutoError(errorMessage(error))
      }
    }, [sessionId, autoRead])

    useEffect(() => {
      if (isStreaming) return
      let cancelled = false
      fetchSpokenReply(host.iii, sessionId)
        .then((text) => {
          if (!cancelled) setLastReply(text)
        })
        .catch(() => {
          if (!cancelled) setLastReply(null)
        })
      return () => {
        cancelled = true
      }
    }, [sessionId, isStreaming])

    // Never freeze availability from a mount-time doctor snapshot. Each
    // explicit attempt is validated by voice::speak against the current config
    // and installed models; failures remain actionable and the buttons retryable.

    // A voice chat ends with its chat, once no pane shows it any more.
    useEffect(() => reading.enter(sessionId), [sessionId])

    // Surface autoplay policy failures and stop automatic retries until the user opts in again.
    useEffect(() => { if (speakState.phase === 'error') setAutoSession(null) }, [speakState.phase])

    const onReadAloud = () => {
      if (!lastReply) return
      const { id, text } = lastReply
      void reader.readMessage({ id: replyId(id, text), session: sessionId, elements: () => entryElements(sessionId, id), asked: true }, text)
    }
    const onReadSelection = () => {
      const place = selectionPlace(window.getSelection()) ?? { id: 'selection', elements: () => [] }
      void reader.readText({ ...place, session: sessionId, asked: true }, selected)
    }

    // The player above has pause and stop then.
    const busy = speakState.phase !== 'idle' && speakState.phase !== 'error'

    if (!shown) return null
    return (
      <div className="voice-turn-summary">
        <button type="button" className="voice-turn-action" aria-pressed={autoRead}
          title="Read assistant text as it arrives, sentence by sentence, in this browser. Does not send messages or keep the microphone open."
          onClick={() => { setAutoError(null); setAutoSession(autoRead ? null : sessionId); stops.current = reading.stops; onStop() }}>
          <Volume2 size={16} />
          {autoRead ? 'Voice chat on' : 'Voice chat'}
        </button>
        {selected && !busy ? <button type="button" className="voice-turn-action"
          onMouseDown={(event) => event.preventDefault()}
          onClick={onReadSelection}
          title={`Read only the selected passage (${selected.length} characters)`}>
          <Volume2 size={16} />Read selection
        </button> : null}
        {busy ? null : <button
          type="button"
          className="voice-turn-action"
          disabled={!hasReply || isStreaming}
          title="Read the last reply aloud; uses the current voice configuration"
          aria-label="Read aloud"
          onClick={onReadAloud}
        >
          <Volume2 size={16} />
          <span>Read aloud</span>
        </button>}
        {autoError ? <span className="voice-turn-error" role="alert">{autoError}</span> : null}
        {autoRead ? <span className="voice-sub">Reading new text as it arrives, in short phrases.</span> : null}
        {speakState.phase === 'error' ? <span className="voice-turn-error">{speakState.message}</span> : null}
      </div>
    )
  }

  return { id: 'voice-read-aloud', render: VoiceTurnSummary }
}
