/**
 * The Overview section: what the worker does right now, in the terms a
 * person chooses. Speech to text (which model, is it here, pick another),
 * read aloud (which engine), open dictation sessions, and the door to the
 * full configuration. Every choice here writes the same `voice`
 * configuration the Settings form edits.
 */

import {
  type Host,
  ShadcnButton,
  ShadcnTable,
  ShadcnTableBody,
  ShadcnTableCell,
  ShadcnTableHead,
  ShadcnTableHeader,
  ShadcnTableRow,
  StatusDot,
} from '@iii-dev/console-ui'
import { Mic, Settings2 } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { modelsDownload } from '../lib/client'
import { NONE, patchConfig, readConfig, setPath, stringAt } from '../lib/config'
import { ModelDownload } from '../lib/ModelDownload'
import { isTranscriptionModel, modelOptions, useModelConfig } from '../lib/models'
import { PiperVoicePicker } from '../lib/PiperVoicePicker'
import type { ProgressById } from '../lib/progress'
import { engineName, readingRoute, routeSummary } from '../lib/reading-route'
import { routerModelOptions, useRouterSpeechModels } from '../lib/router'
import type { DictationListEntry, DoctorResponse, ModelInfo, ModelsListResponse } from '../lib/types'
import { OptionSelect } from '../ui/option-select'
import { StatusBadge } from '../ui/status'
import { Fact, Facts, formatDuration, PanelEmpty, SectionCard, useBusyAction } from './shared'

export type Notice = { kind: 'error' | 'success'; text: string } | null
const REMOTE_MODEL = '__remote_model__'
const COMPUTE_DEVICE_LABELS = {
  coreml: 'Core ML',
  cpu: 'CPU',
  cuda: 'CUDA',
  metal: 'Metal',
  vulkan: 'Vulkan',
}

export function Overview({
  host,
  report,
  models,
  sessions,
  progress,
  onDictate,
  onConfigure,
  onNotice,
  onChanged,
}: {
  host: Host
  report: DoctorResponse
  models: ModelsListResponse | null
  sessions: readonly DictationListEntry[]
  progress: ProgressById
  onDictate: () => void
  onConfigure: () => void
  onNotice: (notice: Notice) => void
  onChanged: () => void
}) {
  const { stt, tts } = report
  const computeDevice = stt.whisper_device ?? stt.final_device
  const [busy, run] = useBusyAction(onNotice, onChanged)
  const live: ModelInfo | undefined = models?.models.find((m) => m.id === stt.live_model)
  const streaming = (models?.models ?? []).filter((m) => m.kind === 'streaming_transducer')
  const transcriptionModels = (models?.models ?? []).filter(isTranscriptionModel)
  const selected = stt.backend === 'local' ? stt.final_model || NONE : stt.backend === 'whisper_cpp' ? stt.model : REMOTE_MODEL
  const selectedModel = transcriptionModels.find((model) => model.id === selected)
  const transcriptionOptions = modelOptions(transcriptionModels, selected !== NONE && selected !== REMOTE_MODEL ? selected : '')
  if (selected === REMOTE_MODEL) transcriptionOptions.unshift(stt.backend === 'off'
    ? { value: REMOTE_MODEL, label: 'Off', description: 'Nothing listens' }
    : { value: REMOTE_MODEL, label: stt.dictation_model ?? stt.model, description: 'New dictation sessions' })
  transcriptionOptions.push({ value: NONE, label: 'Live model only', description: 'English · fast · no punctuation' })
  const routerStt = useRouterSpeechModels(host.iii, 'stt', stt.backend === 'router')
  const routerTts = useRouterSpeechModels(host.iii, 'tts', tts.backend === 'router')
  const [routerTtsModel, setRouterTtsModel] = useState('')
  useEffect(() => {
    if (tts.backend !== 'router') return
    let cancelled = false
    readConfig(host.iii)
      .then((value) => {
        if (!cancelled) setRouterTtsModel(stringAt(value, ['tts', 'router', 'model']))
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [host.iii, tts.backend])

  const choose = (path: readonly string[], next: string, label: string) =>
    run(
      'config',
      patchConfig(host.iii, (current) => setPath(current, path, next)),
      label,
    )

  const download = (id: string) => run(id, modelsDownload(host.iii, { id }), `${id} is installed and ready.`)

  const chooseTranscriptionModel = (id: string) => {
    const model = transcriptionModels.find((entry) => entry.id === id)
    if (model) {
      run('config', patchConfig(host.iii, (current) => useModelConfig(current, model)), `Transcripts use ${model.name}.`)
    } else if (id === NONE) {
      run('config', patchConfig(host.iii, (current) =>
        setPath(setPath(current, ['stt', 'backend'], 'local'), ['stt', 'final_model'], '')), 'Using the live model only.')
    }
  }

  const liveWordsFact = stt.live_service ? (
    <Fact
      label="Live words"
      hint={`${stt.live_service} writes them while you speak, and charges for the sound it hears. Setup turns them off.`}
    >
      <span className="voice-row-value">{stt.live_service}</span>
    </Fact>
  ) : (
    <Fact
      label="Live words"
      hint={<>Shows words as you speak and decides where a sentence ends; it always runs on this machine.</>}
    >
      <span className="voice-choice">
        <OptionSelect
          aria-label="live speech model"
          value={stt.live_model}
          disabled={busy !== null || models === null}
          onChange={(next) => choose(['stt', 'model'], next, `Live words use ${next}.`)}
          options={modelOptions(streaming, stt.live_model)}
        />
        {live ? (
          <ModelDownload
            model={live}
            progress={progress[live.id]}
            busy={busy === live.id}
            disabled={busy !== null}
            onDownload={() => download(live.id)}
          />
        ) : models ? (
          <StatusBadge tone="warn">Not in the catalog</StatusBadge>
        ) : null}
      </span>
    </Fact>
  )

  const providerOf = (model: string) => model.split('::')[0] ?? ''

  // Hidden while a choice is being written: the report it comes from is about to change.
  const route = readingRoute(tts)
  const routeNote = busy === 'config' ? null : routeSummary(route, tts, engineName(tts.backend))

  const ttsAvailability = (() => {
    if (tts.backend !== 'host') return null
    if (tts.available) return <StatusBadge tone="ok">{tts.command}</StatusBadge>
    return <StatusBadge tone="warn">No speech command found</StatusBadge>
  })()

  return (
    <>
      <SectionCard
        title="Speech to text"
        description="How the mic and recordings become text."
        actions={
          <ShadcnButton variant="ghost" size="sm" className="voice-group-ghost" onClick={onConfigure}>
            <Settings2 />
            All settings
          </ShadcnButton>
        }
      >
        <Facts>
          <Fact label="Transcription model" hint="Choose a local model. Parakeet v2 supports English.">
            <span className="voice-choice">
              <OptionSelect
                aria-label="Transcription model"
                value={selected}
                disabled={busy !== null || models === null}
                onChange={chooseTranscriptionModel}
                options={transcriptionOptions}
              />
              {selectedModel ? (
                <ModelDownload
                  model={selectedModel}
                  progress={progress[selectedModel.id]}
                  busy={busy === selectedModel.id || stt.final_state === 'downloading'}
                  disabled={busy !== null}
                  onDownload={() => download(selectedModel.id)}
                />
              ) : models && selected !== NONE && selected !== REMOTE_MODEL ? (
                <StatusBadge tone={stt.backend === 'whisper_cpp' && stt.installed ? 'ok' : 'warn'}>
                  {stt.backend === 'local' ? 'Not in the catalog' : stt.installed ? 'Custom model installed' : 'Custom model missing'}
                </StatusBadge>
              ) : null}
            </span>
          </Fact>
          {computeDevice ? (
            <Fact label="Compute device">
              <span className="voice-row-value">{COMPUTE_DEVICE_LABELS[computeDevice]}</span>
            </Fact>
          ) : null}
          {liveWordsFact}
          {selected !== REMOTE_MODEL ? (
            <Fact label="Runs on" hint="Audio never leaves the worker's machine.">
              <span className="voice-row-value">This machine</span>
            </Fact>
          ) : null}
        </Facts>
        {stt.backend === 'router' ? (
          <Facts>
            <Fact
              label="Default model"
              hint={
                <>
                  Language settings can override this default.{' '}
                  {(stt.dictation_model ?? stt.model) === 'router picks'
                    ? 'The router chooses a provider for each finished sentence in new sessions.'
                    : `New dictation sessions send finished sentences to ${stt.dictation_model ?? stt.model}.`}{' '}
                  The provider's key lives in the router's Settings. Open sessions keep their original route.
                </>
              }
            >
              <span className="voice-choice">
                <OptionSelect
                  aria-label="router speech to text model"
                  value={report.stt.model === 'router picks' ? '' : report.stt.model}
                  disabled={busy !== null || routerStt.models === null}
                  onChange={(next) =>
                    choose(
                      ['stt', 'router', 'model'],
                      next,
                      next ? `Default transcription model set to ${next}.` : 'The router chooses the default model.',
                    )
                  }
                  options={routerModelOptions(
                    routerStt.models,
                    report.stt.model === 'router picks' ? '' : report.stt.model,
                  )}
                />
                {routerStt.models !== null && routerStt.models.length === 0 ? (
                  <StatusBadge tone="warn">No speech models listed</StatusBadge>
                ) : null}
              </span>
            </Fact>
          </Facts>
        ) : null}
        {stt.backend === 'openai' ? (
          <Facts>
            <Fact label="Runs on" hint="Change the endpoint under All settings.">
              <span className="voice-row-value">Configured endpoint</span>
            </Fact>
          </Facts>
        ) : null}
        {stt.problem ? <p className="voice-panel-note voice-warn">{stt.problem}</p> : null}
      </SectionCard>

      <SectionCard title="Read aloud" description="The voice that reads replies and selected text.">
        <Facts>
          <Fact label="Engine">
            <span className="voice-choice">
              <OptionSelect
                aria-label="read aloud engine"
                value={tts.backend}
                disabled={busy !== null}
                onChange={(next) =>
                  choose(['tts', 'backend'], next, next === 'off' ? 'Read aloud is off.' : `Default engine set to ${next}.${route.presetLanguages ? ' Language presets still take precedence.' : ''}`)
                }
                options={[
                  {
                    value: 'piper',
                    label: 'Piper · natural local voice',
                    description: 'Neural voice on the worker, audio in this browser',
                  },
                  {
                    value: 'host',
                    label: 'System voice · basic / robotic',
                    description: 'Generated on the worker, played only in your browser',
                  },
                  {
                    value: 'router',
                    label: 'A speech provider through llm-router',
                    description: 'Audio plays in the browser',
                  },
                  { value: 'openai', label: 'OpenAI-compatible endpoint', description: 'Audio plays in the browser' },
                  { value: 'off', label: 'Off' },
                ]}
              />
              {ttsAvailability}
            </span>
          </Fact>
          {tts.backend === 'piper' ? (
            <Fact
              stack
              label="Neural voice"
              hint={
                <>
                  Processing preference:{' '}
                  {tts.device === 'cpu' ? 'CPU only' : 'Automatic · prefer GPU, fall back to CPU'}. Change under All
                  settings. Automatic is a preference, not confirmation of GPU use.
                </>
              }
            >
              <PiperVoicePicker
                models={models?.models ?? null}
                selected={tts.model ?? ''}
                disabled={busy !== null}
                progress={progress}
                busyId={busy}
                onSelect={(next) => choose(['tts', 'piper', 'model'], next, 'Neural voice selected.')}
                onDownload={download}
              />
              {tts.problem ? <p className="voice-row-hint voice-warn">{tts.problem}</p> : null}
            </Fact>
          ) : null}
          {tts.backend === 'router' ? (
            <Fact label="Model" hint={tts.command ?? 'The voice name and audio format are under All settings.'}>
              <span className="voice-choice">
                <OptionSelect
                  aria-label="router text to speech model"
                  value={routerTtsModel}
                  disabled={busy !== null || routerTts.models === null}
                  onChange={(next) => {
                    const providerChanged = providerOf(next) !== providerOf(routerTtsModel)
                    setRouterTtsModel(next)
                    run(
                      'config',
                      patchConfig(host.iii, (current) => {
                        const withModel = setPath(current, ['tts', 'router', 'model'], next)
                        return providerChanged ? setPath(withModel, ['tts', 'router', 'voice'], '') : withModel
                      }),
                      next
                        ? `Read aloud uses ${next}.${providerChanged ? " Voice reset to that provider's default." : ''}`
                        : 'The router picks the voice model.',
                    )
                  }}
                  options={routerModelOptions(routerTts.models, routerTtsModel)}
                />
                {routerTts.models !== null && routerTts.models.length === 0 ? (
                  <StatusBadge tone="warn">No speech models listed</StatusBadge>
                ) : null}
              </span>
            </Fact>
          ) : null}
          {routeNote ? (
            <Fact label="Language presets" hint={routeNote}>
              <StatusBadge tone={route.state === 'ready' ? 'ok' : 'warn'}>
                {route.presetsUnverified ? 'Unverified' : !route.presetsReady ? 'Cannot read' : route.deviceOnlyLanguages > 0 ? 'Partial' : 'Read first'}
              </StatusBadge>
            </Fact>
          ) : null}
          <Fact label="Playback" hint="Audio is returned to the browser that asked for it.">
            <span className="voice-row-value">This browser only</span>
          </Fact>
        </Facts>
      </SectionCard>

      <SectionCard
        title="Dictation sessions"
        description="Live recognizer sessions on the worker, from any browser."
        actions={sessions.length > 0 ? <StatusBadge tone="busy">{sessions.length} running</StatusBadge> : null}
      >
        {sessions.length === 0 ? (
          <PanelEmpty
            title="No dictation running"
            description="Hold the mic in the chat composer to talk, or start a session to watch the recognizer work."
            action={
              <ShadcnButton variant="secondary" size="sm" onClick={onDictate}>
                <Mic />
                Start dictation
              </ShadcnButton>
            }
          />
        ) : (
          <ShadcnTable className="voice-table">
            <ShadcnTableHeader>
              <ShadcnTableRow>
                <ShadcnTableHead>Session</ShadcnTableHead>
                <ShadcnTableHead>Audio</ShadcnTableHead>
                <ShadcnTableHead>Sentences</ShadcnTableHead>
                <ShadcnTableHead>Idle</ShadcnTableHead>
              </ShadcnTableRow>
            </ShadcnTableHeader>
            <ShadcnTableBody>
              {sessions.map((s) => (
                <ShadcnTableRow key={s.session_id}>
                  <ShadcnTableCell>
                    <span className="voice-choice">
                      <StatusDot tone="accent" pulse={s.idle_secs < 2} />
                      <span className="voice-mono">{s.session_id.slice(0, 10)}</span>
                    </span>
                  </ShadcnTableCell>
                  <ShadcnTableCell>{formatDuration(s.duration_secs)}</ShadcnTableCell>
                  <ShadcnTableCell>{s.segments}</ShadcnTableCell>
                  <ShadcnTableCell>{formatDuration(s.idle_secs)}</ShadcnTableCell>
                </ShadcnTableRow>
              ))}
            </ShadcnTableBody>
          </ShadcnTable>
        )}
      </SectionCard>
    </>
  )
}
