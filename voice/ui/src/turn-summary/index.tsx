/**
 * Read the last assistant reply in this browser, never on the worker's host.
 * The row only shows when `tts.chat_controls` is on (off by default: most
 * people dictate far more than they listen, and the composer footer is
 * theirs); the voice page keeps read-aloud regardless.
 */

import type { Host, SessionTurnSummaryProps, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Volume2 } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { doctor, speakFromReport } from '../lib/client'
import { useSettingsChanged } from '../lib/settings-events'
import { readingRoute } from '../lib/reading-route'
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
    const latest = useRef(0)
    const refresh = useCallback(() => {
      const request = ++latest.current
      void doctor(host.iii)
        .then((next) => {
          if (request === latest.current) setReport(next)
        })
        .catch(() => {
          // Keep the last report. The worker still checks every request.
        })
    }, [host])
    useEffect(() => {
      refresh()
      return () => { latest.current++ }
    }, [refresh])
    useEffect(() => { if (failed) refresh() }, [failed, refresh])
    const shown = report !== null && report.chat_controls !== false
    const [lastReply, setLastReply] = useState<SpokenReply | null>(null)
    const [selected, setSelected] = useState('')
    const [autoSession, setAutoSession] = useState<{ id: string; via: string; instance?: string; revision?: number; routerProvider?: string } | null>(null)
    const [autoError, setAutoError] = useState<string | null>(null)
    const route = report && readingRoute(report.tts)
    // Where the text goes: a session never follows it to somewhere else by itself.
    const presetsRead = (route?.presetLanguages ?? 0) > 0
    const via = `${route?.engineIsLocal ? 'local' : report?.tts.backend}${presetsRead ? ' after presets' : ''}`
    const chatProblem = report?.chat_problem ?? (route?.state === 'off' ? 'Reading is off.' : undefined)
    const autoRead = autoSession?.id === sessionId && autoSession.via === via && autoSession.instance === report?.worker_instance
      && (via === 'local' || autoSession.revision === report?.tts_revision)
      && autoSession.routerProvider === report?.chat_router_provider
      && report?.chat_controls !== false && route !== null && !chatProblem
    // A refresh must neither resubscribe mid-reply nor silently take a local
    // session to a provider. Each queued chunk keeps its route checks.
    const streamReport = useRef<DoctorResponse | null>(null)
    useEffect(() => {
      streamReport.current = autoRead ? report : null
      if (autoSession && !autoRead) {
        setAutoSession(null)
        onStop()
      }
    }, [autoRead, autoSession, report, onStop])
    useSettingsChanged(host, (choice) => {
      // A new choice can redirect speech. Stop before refreshing the report.
      if (choice?.for === 'reading' && choice.state === 'chosen' && autoRead && via !== 'local') {
        streamReport.current = null
        setAutoSession(null)
        setAutoError('The voice choice changed. Turn Voice chat on again to go on.')
        onStop()
      }
      refresh()
    }, shown, route?.canSpeak === false || !!chatProblem)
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
          onStarted: onStop,
          streaming: {
            prepare: (text, complete) => host.iii.call('voice::speech::prepare', { text, complete }),
            onChunk: (text) => {
              const snapshot = streamReport.current
              if (snapshot) enqueue(() => speakFromReport(host.iii, { text, text_format: 'plain' }, snapshot, 'queued'))
            },
          },
          onReply: setLastReply,
          onError: (error) => { setAutoError(errorMessage(error)); setAutoSession(null); onStop() },
        })
      } catch (error) {
        setAutoError(errorMessage(error))
      }
    }, [sessionId, autoRead, enqueue, onStop])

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

    if (!shown) return null
    return (
      <div className="voice-turn-summary">
        {route?.engineIsLocal && presetsRead ? (
          <span className="voice-sub">Language presets can send chat text to a speech provider even with a local engine.</span>
        ) : report.tts.backend === 'router' || report.tts.backend === 'openai' ? (
          <span className="voice-sub">Reading sends chat text to a speech provider.</span>
        ) : null}
        {chatProblem ? <span className="voice-sub">{chatProblem}</span>
          : report.chat_router_provider ? <span className="voice-sub">Voice chat provider: {report.chat_router_provider}</span> : null}
        <button type="button" className="voice-turn-action" aria-pressed={autoRead}
          title={chatProblem ?? 'Read replies as they arrive.'}
          disabled={!!chatProblem}
          onClick={() => { setAutoError(null); setAutoSession(autoRead ? null : { id: sessionId, via, instance: report.worker_instance, revision: report.tts_revision, routerProvider: report.chat_router_provider }); if (autoRead) onStop() }}>
          <Volume2 size={16} />
          {autoRead ? 'Voice chat on' : 'Voice chat'}
        </button>
        {selected && !busy ? <button type="button" className="voice-turn-action"
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => { const text = selected; void play(() => speakFromReport(host.iii, { text, text_format: 'plain' }, report)) }}
          title={`Read only the selected passage (${selected.length} characters).`}>
          <Volume2 size={16} />Read selection
        </button> : null}
        <button
          type="button"
          className="voice-turn-action"
          disabled={!busy && (!hasReply || isStreaming)}
          title={busy ? 'Stop reading' : 'Read the last reply aloud.'}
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
