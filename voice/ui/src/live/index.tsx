/**
 * The `voice-live` turn summary: while a dictation runs, a row right above
 * the composer shows a pulsing dot, the words as they arrive and what the
 * person should know meanwhile. The slot renders on every layout, so phones
 * (where the chat header hides chips) still see what the recognizer heard
 * before it lands in the composer. Where the composer's own bar says that it
 * listens, the row comes with the first words, and not without them. What is
 * said into another box shows no words here, only what the person should know.
 */

import { type SessionTurnSummaryProps, type SessionTurnSummaryRegistration, StatusDot } from '@iii-dev/console-ui'
import type { DictationController } from '../lib/dictation'
import { useDictation } from '../lib/dictation'

const PARTIAL_MAX_CHARS = 160

export function createVoiceLiveSummary(controller: DictationController, besideTheBar: boolean, forField: () => boolean = () => false): SessionTurnSummaryRegistration {
  function VoiceLiveSummary(_props: SessionTurnSummaryProps) {
    const { state } = useDictation(controller)
    const listening = state.status === 'listening' || state.status === 'starting'
    // Stop is not instant: the last sentence's second pass and the clean-up
    // model run before the text lands, so the row stays with a label.
    const finishing = state.status === 'stopping'
    if (!listening && !finishing) return null
    if (forField()) {
      return state.notice ? <output className="voice-live-notice" aria-live="polite">{state.notice}</output> : null
    }
    if (besideTheBar && state.committed.length === 0 && !state.partial && !state.notice) return null
    const settled = state.committed.slice(-2).join(' ')
    const room = Math.max(0, PARTIAL_MAX_CHARS - state.partial.length)
    const settledShown = settled.length > room ? `…${settled.slice(settled.length - room)}` : settled
    const idle = state.status === 'starting' ? 'starting…' : 'listening'
    return (
      <output className="voice-live" aria-live="polite">
        <StatusDot tone="accent" pulse />
        <span className="voice-live-text">
          {finishing ? (
            <span className="voice-live-partial">cleaning up…</span>
          ) : settledShown || state.partial ? (
            <>
              {settledShown}
              {settledShown && state.partial ? ' ' : ''}
              {state.partial ? (
                <span
                  className="voice-live-partial"
                  title="Live words; the final text arrives when the sentence ends"
                >
                  {state.partial}
                </span>
              ) : null}
            </>
          ) : (
            idle
          )}
          {state.notice ? <span className="voice-live-notice">{state.notice}</span> : null}
        </span>
      </output>
    )
  }

  return { id: 'voice-live', render: VoiceLiveSummary }
}
