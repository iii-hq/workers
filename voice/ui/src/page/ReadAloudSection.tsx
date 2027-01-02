/**
 * The Read aloud section: type or paste text and hear it through the
 * configured backend. Every backend returns audio to this browser, with a
 * local Stop control that also ignores a pending synthesis response.
 */

import { type Host, ShadcnButton, ShadcnTextarea, StatusPanel } from '@iii-dev/console-ui'
import { Square, Volume2 } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { choicesList, readsNow } from '../lib/choices'
import { speak } from '../lib/client'
import { useBrowserPlayback } from '../lib/playback'
import { readBy, readParts, useReadingSettings } from '../lib/reading-settings'
import type { PreparedSpeech } from '../lib/streaming-speech'
import type { DoctorResponse } from '../lib/types'
import { StatusBadge } from '../ui/status'
import { ReadingCard } from './ReadingCard'
import { Fact, Facts, PanelBody, SectionCard } from './shared'

const SAMPLE = 'Build finished. Three tests failed in the billing module; the rest passed.'

export function ReadAloudSection({ host, report, onSetup }: { host: Host; report: DoctorResponse; onSetup: () => void }) {
  const [text, setText] = useState(SAMPLE)
  const [selection, setSelection] = useState({ start: 0, end: 0 })
  const selectedText = text.slice(selection.start, selection.end).trim()
  const { state, play, stop, setSound } = useBrowserPlayback()
  const settings = useReadingSettings()
  // Changed while it reads, it is heard at once.
  useEffect(() => setSound(settings.speed ?? 1, settings.volume), [setSound, settings.speed, settings.volume])
  // Switched off, also from elsewhere: its Stop button goes, and so does the sound.
  const isOn = report.parts?.read_aloud !== false
  useEffect(() => { if (!isOn) stop() }, [isOn, stop])
  const { tts } = report
  const disabled = tts.backend === 'off' || !tts.available
  const busy = state.phase !== 'idle' && state.phase !== 'error'
  const onSpeak = () => {
    const body = selectedText || text.trim()
    if (!body) return
    void play(async () => {
      const reads = settings.voice ? readsNow((await choicesList(host.iii)).reading) : null
      const said = await host.iii.call<PreparedSpeech>('voice::speech::prepare', { text: body, complete: true, ...readParts(settings) })
      return speak(host.iii, { text: said.text, text_format: 'plain', ...readBy(settings, reads) })
    })
  }

  return (
    <>
      <ReadingCard host={host} voiceChat={report.parts?.voice_chat !== false} onSetup={onSetup} />
      {isOn ? <>
      <SectionCard
        title="Read aloud"
        description="Type or paste text and hear it in the configured voice."
        actions={
          <StatusBadge tone={tts.available ? 'ok' : 'off'}>
            {tts.backend === 'host' ? (tts.command ?? 'host') : tts.backend}
          </StatusBadge>
        }
      >
        <PanelBody>
          <ShadcnTextarea
            className="voice-textarea"
            value={text}
            onChange={(event) => {
              setText(event.target.value)
              setSelection({ start: 0, end: 0 })
            }}
            onSelect={(event) =>
              setSelection({ start: event.currentTarget.selectionStart, end: event.currentTarget.selectionEnd })
            }
            rows={4}
            aria-label="text to read aloud"
            placeholder="Type something to hear it…"
          />
          <p className="voice-row-hint">
            Select a passage to read only that text. Markdown formatting is not spoken; what else is left out is set above.
          </p>
          <div className="voice-inline-actions">
            {busy ? (
              <ShadcnButton onClick={stop}>
                <Square />
                Stop
              </ShadcnButton>
            ) : (
              <ShadcnButton onClick={onSpeak} disabled={disabled || !text.trim()}>
                <Volume2 />
                {selectedText ? 'Read selection' : 'Speak'}
              </ShadcnButton>
            )}
            <ShadcnButton variant="ghost" onClick={() => setText(SAMPLE)} disabled={text === SAMPLE}>
              Reset sample
            </ShadcnButton>
            {state.phase === 'loading' ? (
              <span className="voice-row-hint" role="status">
                Generating audio for this browser…
              </span>
            ) : null}
          </div>
          {state.phase === 'error' ? (
            <StatusPanel variant="alert" headline="Could not speak" detail={state.message} />
          ) : null}
          {disabled ? (
            <StatusPanel
              variant="warn"
              headline={tts.backend === 'off' ? 'Read-aloud is off' : 'Read-aloud is not ready'}
              detail={
                tts.problem ??
                (tts.backend === 'off'
                  ? 'Choose who reads aloud on Setup.'
                  : 'Setup says what the chosen voice still needs.')
              }
            />
          ) : null}
        </PanelBody>
      </SectionCard>
      <SectionCard title="How replies are read">
        <Facts>
          <Fact label="In chat" hint="A button under each finished reply. Mark text in the reply first, and it reads from there." />
          <Fact
            label="Where it plays"
            hint="Audio is generated by the worker or the configured provider and returned only to this browser. Nothing plays on the server; Stop affects only this browser."
          />
        </Facts>
      </SectionCard>
      </> : null}
    </>
  )
}
