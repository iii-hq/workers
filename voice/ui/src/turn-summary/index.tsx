/**
 * Read the last assistant reply in this browser, never on the worker's host.
 * The row only shows when `tts.chat_controls` is on (off by default: most
 * people dictate far more than they listen, and the composer footer is
 * theirs) or this person has new answers read by themselves; the voice page
 * keeps read-aloud regardless. The word that is heard
 * lights up in the chat, and a click on another word reads on from there
 * (`../read`).
 */

import type { Host, SessionTurnSummaryProps, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Volume2 } from '@iii-workers/icons'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { doctor } from '../lib/client'
import type { PlaybackState } from '../lib/playback'
import { onPassedOn, takeTurn } from '../lib/one-reader'
import { readingSettings, readParts, useReadingSettings } from '../lib/reading-settings'
import { fetchSpokenReply, selectedChatText, subscribeAutoReplies, type SpokenReply } from '../lib/voice-chat'
import { replyId } from '../read/reader'
import type { Reading } from '../read/reading'
import { entryElements, isChatSeen, selectionPlace } from '../read/shown'
import { maySpeak } from '../lib/while-on'

const IDLE: PlaybackState = { phase: 'idle' }
/** A chat goes behind another one in its pane without a word to this row. */
const LOOK_MS = 400

export function createVoiceTurnSummary(host: Host, reading: Reading): SessionTurnSummaryRegistration {
  const { playback, reader } = reading

  function VoiceTurnSummary({ sessionId, isStreaming }: SessionTurnSummaryProps) {
    // Hidden until the worker says otherwise. Workers before 0.2 do not
    // report the flag; they always showed the row.
    const [controls, setControls] = useState(false)
    const [voice, setVoice] = useState(false)
    // The row stays when one of them is switched: the other one's reading goes on.
    const { voice_chat: voiceChat, read_aloud: readAloud } = useSyncExternalStore(reading.subscribeParts, reading.getParts, reading.getParts)
    useEffect(() => {
      let cancelled = false
      doctor(host.iii)
        .then((res) => {
          if (cancelled) return
          setControls(res.chat_controls ?? true)
          setVoice(maySpeak(res) && res.tts.available)
        })
        .catch(() => {
          if (!cancelled) setControls(false)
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
    // What was pressed for this chat; until then the person's setting holds.
    const [press, setPress] = useState<{ session: string; to: 'on' | 'off' } | null>(null)
    const pressed = press?.session === sessionId ? press.to : null
    const setPressed = (to: 'on' | 'off' | null) => setPress(to && { session: sessionId, to })
    const [autoError, setAutoError] = useState<string | null>(null)
    const byItself = useReadingSettings().auto && voice && voiceChat
    const shown = controls || byItself
    const [seen, setSeen] = useState(false)
    useEffect(() => {
      if (!byItself) return
      const look = () => setSeen(isChatSeen(sessionId))
      look()
      const timer = window.setInterval(look, LOOK_MS)
      return () => window.clearInterval(timer)
    }, [byItself, sessionId])
    // Something else is read. What was switched on by hand is over then; the setting waits for its end.
    const taken = reading.taken(sessionId)
    const wanted = shown && voiceChat && !taken && (pressed ? pressed === 'on' : byItself && seen)
    useEffect(() => { if (taken && pressed === 'on') setPressed(null) }, [taken, pressed])
    const stops = useRef(reading.stopsOf(sessionId))
    const stopped = reading.stopsOf(sessionId) !== stops.current
    useEffect(() => {
      if (!stopped) return
      stops.current = reading.stopsOf(sessionId)
      setPressed('off')
    }, [stopped])

    // This chat is to be silent, in every pane.
    const latest = useRef({ sessionId, silent: false })
    latest.current = { sessionId, silent: taken || stopped || pressed === 'off' }

    const [turn, setTurn] = useState(false)
    const byHand = pressed === 'on'
    useEffect(() => {
      if (!wanted) return
      const take = () => takeTurn(sessionId, byHand, () => setTurn(true), () => {
        setTurn(false)
        setPressed(null)
      })
      let release = take()
      // The place that read this chat may be gone by now.
      const again = () => {
        if (byHand || turnRef.current) return
        release()
        release = take()
      }
      window.addEventListener('focus', again)
      const passedOn = onPassedOn(sessionId, again)
      return () => {
        window.removeEventListener('focus', again)
        passedOn()
        // Another pane goes on with the chat when this one goes, or shows another.
        release(latest.current.sessionId !== sessionId || !latest.current.silent)
        setTurn(false)
      }
    }, [wanted, byHand, sessionId])
    const turnRef = useRef(turn)
    turnRef.current = turn
    const autoRead = wanted && !stopped && turn
    const replyRef = useRef(lastReply)
    replyRef.current = lastReply
    const hasReply = lastReply !== null

    useEffect(() => {
      setSelected('')
      stops.current = reading.stopsOf(sessionId)
      setPressed(null)
      setAutoError(null)
      setLastReply(null)
      const update = () => setSelected(selectedChatText(window.getSelection(), sessionId))
      document.addEventListener('selectionchange', update)
      return () => document.removeEventListener('selectionchange', update)
    }, [sessionId])

    useEffect(() => {
      if (!autoRead) return
      // For a whole answer: what was read of it can't be taken back by a switch.
      let parts = readParts(readingSettings())
      try {
        const end = subscribeAutoReplies(host.iii, sessionId, {
          initialReplyId: replyRef.current?.id,
          readReply: (turnId) => fetchSpokenReply(host.iii, sessionId, turnId),
          onStarted: () => {
            parts = readParts(readingSettings())
            // Only what is read here: another chat may be heard meanwhile.
            reading.leave(sessionId)
          },
          streaming: {
            prepare: (text, complete) => reading.prepare(text, complete, parts),
            onText: (id, text, limit, blocks) => reader.grow({ id, blocks, session: sessionId, elements: () => entryElements(sessionId, id), code: parts.code, asked: false }, text, limit),
            onChunk: (text) => reader.next(text),
          },
          onReply: setLastReply,
          onError: (error) => { setAutoError(errorMessage(error)); setPressed('off'); reading.leave(sessionId) },
        })
        return () => {
          end()
          // Behind another chat, or read somewhere else now.
          reading.leave(sessionId)
        }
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
    // Switching it off ends the reading, and with it what the player says of the error: that is kept here.
    useEffect(() => {
      if (speakState.phase !== 'error') return
      if (now && !now.asked) setAutoError(speakState.message)
      setPressed('off')
    }, [speakState.phase])

    const onToggle = () => {
      setAutoError(null)
      setPressed(on ? 'off' : 'on')
      if (on) reading.silence(sessionId)
      else reader.stop()
      stops.current = reading.stopsOf(sessionId)
    }
    const onReadAloud = () => {
      setAutoError(null)
      if (!lastReply) return
      const { id, text, blocks } = lastReply
      void reader.readMessage({ id: replyId(id, text), blocks, session: sessionId, elements: () => entryElements(sessionId, id), code: readingSettings().code, asked: true }, text)
    }
    const onReadSelection = () => {
      setAutoError(null)
      const place = selectionPlace(window.getSelection()) ?? { id: 'selection', elements: () => [] }
      void reader.readText({ ...place, session: sessionId, asked: true }, selected)
    }

    // The player above has pause and stop then.
    const busy = speakState.phase !== 'idle' && speakState.phase !== 'error'

    const on = wanted && !stopped && (turn || byHand)

    if (!shown) return null
    return (
      <div className="voice-turn-summary">
        {voiceChat ? <button type="button" className="voice-turn-action" aria-pressed={on}
          title="Read assistant text as it arrives, sentence by sentence, in this browser. Does not send messages or keep the microphone open."
          onClick={onToggle}>
          <Volume2 size={16} />
          {on ? 'Voice chat on' : 'Voice chat'}
        </button> : null}
        {readAloud && selected && !busy ? <button type="button" className="voice-turn-action"
          onMouseDown={(event) => event.preventDefault()}
          onClick={onReadSelection}
          title={`Read only the selected passage (${selected.length} characters)`}>
          <Volume2 size={16} />Read selection
        </button> : null}
        {busy || !readAloud ? null : <button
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
        {on ? <span className="voice-sub">Reading new text as it arrives, in short phrases.</span> : null}
        {speakState.phase === 'error' && !autoError ? <span className="voice-turn-error">{speakState.message}</span> : null}
      </div>
    )
  }

  return { id: 'voice-read-aloud', render: VoiceTurnSummary }
}
