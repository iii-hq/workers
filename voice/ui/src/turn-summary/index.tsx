/**
 * Read the last assistant reply in this browser, never on the worker's host.
 * The row only shows when `tts.chat_controls` is on (off by default: most
 * people dictate far more than they listen, and the composer footer is
 * theirs); the voice page keeps read-aloud regardless.
 */

import type { Host, SessionTurnSummaryProps, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Volume2 } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { doctor, speakFromReport } from '../lib/client'
import type { DoctorResponse } from '../lib/types'
import { useBrowserPlayback } from '../lib/playback'
import { fetchSpokenReply, selectedChatText, subscribeAutoReplies, type SpokenReply } from '../lib/voice-chat'

export function createVoiceTurnSummary(host: Host): SessionTurnSummaryRegistration {
  function VoiceTurnSummary({ sessionId, isStreaming }: SessionTurnSummaryProps) {
    // Hidden until the worker says otherwise. Workers before 0.2 do not
    // report the flag; they always showed the row.
    const [report, setReport] = useState<DoctorResponse | null>(null)
    const { state: speakState, play, enqueue, stop: onStop } = useBrowserPlayback()
    const failed = speakState.phase === 'error'
    const needsReport = report === null
    useEffect(() => {
      // Keep the request bound to its original report. A failure refreshes
      // the next explicit attempt without replaying any text.
      if (!needsReport && !failed) return
      let cancelled = false
      doctor(host.iii)
        .then((res) => {
          if (!cancelled) setReport(res)
        })
        .catch(() => {
          if (!cancelled && !failed) setReport(null)
        })
      return () => {
        cancelled = true
      }
    }, [failed, host, needsReport])
    const [lastReply, setLastReply] = useState<SpokenReply | null>(null)
    const [selected, setSelected] = useState('')
    const [autoSession, setAutoSession] = useState<string | null>(null)
    const [autoError, setAutoError] = useState<string | null>(null)
    const autoRead = autoSession === sessionId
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
      if (!autoRead || !report) return
      try {
        return subscribeAutoReplies(host.iii, sessionId, {
          initialReplyId: replyRef.current?.id,
          readReply: (turnId) => fetchSpokenReply(host.iii, sessionId, turnId),
          onStarted: onStop,
          streaming: {
            prepare: (text, complete) => host.iii.call('voice::speech::prepare', { text, complete }),
            onChunk: (text) => enqueue(() => speakFromReport(host.iii, { text, text_format: 'plain' }, report)),
          },
          onReply: setLastReply,
          onError: (error) => { setAutoError(errorMessage(error)); setAutoSession(null); onStop() },
        })
      } catch (error) {
        setAutoError(errorMessage(error))
      }
    }, [sessionId, autoRead, enqueue, onStop, report])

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

    // A different chat must not inherit playback or a pending response.
    useEffect(() => () => onStop(), [sessionId, onStop])

    // Surface autoplay policy failures and stop automatic retries until the user opts in again.
    useEffect(() => { if (speakState.phase === 'error') setAutoSession(null) }, [speakState.phase])

    const onReadAloud = () => {
      if (lastReply && report) void play(() => speakFromReport(host.iii, { text: lastReply.text, text_format: 'markdown' }, report))
    }


    const busy = speakState.phase === 'speaking' || speakState.phase === 'loading'

    if (!report || report.chat_controls === false) return null
    return (
      <div className="voice-turn-summary">
        {(report.tts.presets?.languages ?? 0) > 0 ? (
          <span className="voice-sub">Language presets can send chat text to a speech provider even with a local engine.</span>
        ) : report.tts.backend === 'router' || report.tts.backend === 'openai' ? (
          <span className="voice-sub">Reading sends chat text to a speech provider.</span>
        ) : null}
        <button type="button" className="voice-turn-action" aria-pressed={autoRead}
          title="Read replies as they arrive. Language presets can send text to a speech provider even with a local engine."
          onClick={() => { setAutoError(null); setAutoSession(autoRead ? null : sessionId); if (autoRead) onStop() }}>
          <Volume2 size={16} />
          {autoRead ? 'Voice chat on' : 'Voice chat'}
        </button>
        {selected && !busy ? <button type="button" className="voice-turn-action"
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => { const text = selected; void play(() => speakFromReport(host.iii, { text, text_format: 'plain' }, report)) }}
          title={`Read only the selected passage (${selected.length} characters). Language presets may send text to a provider.`}>
          <Volume2 size={16} />Read selection
        </button> : null}
        <button
          type="button"
          className="voice-turn-action"
          disabled={!busy && (!hasReply || isStreaming)}
          title={busy ? 'Stop reading' : 'Read the last reply aloud. Language presets may send text to a provider.'}
          aria-label={busy ? 'Stop reading aloud' : 'Read aloud'}
          onClick={busy ? () => { setAutoSession(null); onStop() } : onReadAloud}
        >
          <Volume2 size={16} />
          <span>{busy ? 'Stop' : 'Read aloud'}</span>
        </button>
        {autoError ? <span className="voice-turn-error" role="alert">{autoError}</span> : null}
        {autoRead ? <span className="voice-sub">Reading new text as it arrives, in short phrases.</span> : null}
        {speakState.phase === 'error' ? <span className="voice-turn-error">{speakState.message}</span> : null}
      </div>
    )
  }

  return { id: 'voice-read-aloud', render: VoiceTurnSummary }
}
