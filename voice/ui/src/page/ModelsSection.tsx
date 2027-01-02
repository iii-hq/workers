/**
 * The Models section: every speech model the worker knows, what each one
 * is for, whether it is on disk, and the actions: download, remove, use
 * it. Rows, not a table, so a narrow pane still reads. Choosing a model
 * writes the same `voice` configuration the Settings form edits.
 */

import { ConfirmDialog, type Host, Selector, ShadcnButton, ShadcnCheckbox } from '@iii-dev/console-ui'
import { Check, Mic, Trash2, Volume2 } from '@iii-workers/icons'
import { useState } from 'react'
import { modelsDownload, modelsRemove } from '../lib/client'
import { patchConfig } from '../lib/config'
import { ModelDownload } from '../lib/ModelDownload'
import { modelUseLabel, splitModelsByPurpose, supportsLanguage, useModelConfig } from '../lib/models'
import { PiperLanguageFilter } from '../lib/PiperVoicePicker'
import { filterPiperVoices, languageSearchTerms, normalizeLanguageSearch } from '../lib/piper-languages'
import type { ProgressById } from '../lib/progress'
import { voiceSetupTranscriptionOptions } from '../lib/setup'
import type { DoctorResponse, ModelInfo, ModelsListResponse } from '../lib/types'
import { StatusBadge } from '../ui/status'
import type { Notice } from './Overview'
import { Fact, Facts, formatBytes, LoadingRows, PanelBody, PanelEmpty, SectionCard, useBusyAction, useVoiceFresh } from './shared'
import { CustomModelsSection } from './CustomModelsSection'

export function ModelsSection({
  host,
  report,
  models,
  progress,
  onNotice,
  onChanged,
}: {
  host: Host
  report?: DoctorResponse
  models: ModelsListResponse | null
  progress: ProgressById
  onNotice: (notice: Notice) => void
  onChanged: () => void
}) {
  const fresh = useVoiceFresh()
  const [busy, run] = useBusyAction(onNotice, onChanged)
  const [removing, setRemoving] = useState<ModelInfo | null>(null)
  const [piperLanguage, setPiperLanguage] = useState('')
  const [listeningLanguage, setListeningLanguage] = useState('')
  const [recommendedOnly, setRecommendedOnly] = useState(false)
  const { listening, reading } = splitModelsByPurpose(models?.models ?? [])
  const locale = typeof navigator === 'undefined' ? 'en' : navigator.language
  const languageNames = new Intl.DisplayNames(['en'], { type: 'language' })
  const languageOptions = [...new Set([
    ...(models?.whisper_languages ?? []),
    ...listening.flatMap((model) => model.languages.filter((code) => code !== 'multilingual').map((code) => code.split('-')[0])),
  ])].map((code) => {
    const keywords = languageSearchTerms(code, locale)
    return { value: code, label: languageNames.of(code) ?? code, keywords: [...keywords, ...keywords.map(normalizeLanguageSearch)] }
  }).sort((a, b) => a.label.localeCompare(b.label))
  const recommendations = listeningLanguage ? voiceSetupTranscriptionOptions(listening, listeningLanguage) : []
  const recommendedIds = new Set(recommendations.map(({ model }) => model.id))
  const visibleListening = listeningLanguage ? [
    ...recommendations.map(({ model }) => model),
    ...(!recommendedOnly ? listening.filter((model) => supportsLanguage(model, listeningLanguage) && !recommendedIds.has(model.id)) : []),
  ] : listening
  const visibleReading = piperLanguage.trim()
    ? filterPiperVoices(reading, piperLanguage, locale)
    : reading.filter((m) => m.installed)

  const roleOf = (m: ModelInfo): 'transcripts' | 'live words' | 'read aloud' | null => {
    if (!report) return null
    if (m.kind === 'piper_onnx' && report.tts.backend === 'piper' && report.tts.model === m.id) return 'read aloud'
    if (report.stt.backend === 'whisper_cpp' && m.kind === 'whisper_ggml' && m.id === report.stt.model)
      return 'transcripts'
    if (report.stt.backend === 'local' && m.id === report.stt.final_model) return 'transcripts'
    if (m.id === report.stt.live_model && !report.stt.live_service) return 'live words'
    return null
  }

  const pickModel = (m: ModelInfo) =>
    run(
      m.id,
      patchConfig(host.iii, (current) => useModelConfig(current, m)),
      `${m.name} is selected.${m.installed ? '' : ' Download it before use.'}`,
    )

  const removingDescription = (() => {
    if (!removing) return undefined
    const reuse =
      removing.kind === 'piper_onnx'
        ? 'Download it again before reading aloud with Piper.'
        : removing.kind === 'whisper_ggml'
          ? 'Download it again before using it with whisper.cpp.'
          : roleOf(removing)
            ? 'It is in use: dictation needs it again, or another choice on Setup.'
            : 'Download it again before using it.'
    return `${formatBytes(removing.size_bytes)} will be deleted from the models directory. ${reuse}`
  })()

  const installedCount = (group: readonly ModelInfo[]) =>
    models ? (
      <span className="voice-row-hint">
        {group.filter((m) => m.installed).length} of {group.length} installed
      </span>
    ) : null

  // The same actions, progress and removal confirmation serve both categories.
  const renderModels = (group: readonly ModelInfo[], label: string) => (
    <ul className="voice-model-list" aria-label={label}>
      {group.map((m) => {
        const downloading = Boolean(progress[m.id] && !progress[m.id].done) || busy === `download:${m.id}`
        const role = roleOf(m)
        const purpose =
          m.kind === 'piper_onnx'
            ? 'neural read aloud · requires Piper'
            : m.kind === 'whisper_ggml'
              ? 'multilingual transcripts · embedded Whisper'
              : m.kind === 'offline_nemo_transducer'
                ? 'accurate transcripts, punctuation'
                : 'live words while speaking'
        return (
          <li key={m.id} className="voice-model-row">
            <div className="voice-model-main">
              <span className="voice-choice">
                <span className="voice-row-label">{m.name}</span>
                {m.id === recommendations[0]?.model.id ? <StatusBadge tone="ok">Recommended</StatusBadge> : null}
                {role ? <StatusBadge tone="ok">In use for {role}</StatusBadge> : null}
              </span>
              <span className="voice-row-hint">
                {purpose} · {m.languages.join(', ')} · {formatBytes(m.size_bytes)}
              </span>
              <span className="voice-row-hint">
                {m.author ? `by ${m.author}` : ''}
                {m.author && m.license ? ' · ' : ''}
                {m.source ? (
                  <a className="voice-link" href={m.source} target="_blank" rel="noreferrer">
                    {m.license ?? 'model card'}
                  </a>
                ) : (
                  (m.license ?? '')
                )}
                {' · '}
                <span className="voice-mono">{m.id}</span>
              </span>
            </div>
            <ModelDownload
              className="voice-model-footer"
              model={m}
              progress={progress[m.id]}
              busy={busy === `download:${m.id}`}
              disabled={!fresh || busy !== null}
              onDownload={() =>
                run(`download:${m.id}`, modelsDownload(host.iii, { id: m.id }), `${m.name} is installed.`)
              }
              actions={
                <>
                  {!role ? (
                    <ShadcnButton
                      variant={m.installed ? 'default' : 'secondary'}
                      size="sm"
                      aria-label={`${modelUseLabel(m)}: ${m.name}`}
                      disabled={!fresh || busy !== null || downloading}
                      onClick={() => pickModel(m)}
                    >
                      <Check />
                      {modelUseLabel(m)}
                    </ShadcnButton>
                  ) : null}
                  {m.installed ? (
                    <ShadcnButton
                      variant="ghost"
                      size="sm"
                      className="voice-model-remove"
                      aria-label={`Remove ${m.name}`}
                      disabled={!fresh || busy !== null || downloading}
                      onClick={() => setRemoving(m)}
                    >
                      <Trash2 />
                      Remove
                    </ShadcnButton>
                  ) : null}
                </>
              }
            />
          </li>
        )
      })}
    </ul>
  )

  return (
    <>
      <SectionCard
        title={
          <span className="voice-choice">
            <Mic size={16} />
            Listening models
          </span>
        }
        description="Speech to text for Dictate and Transcribe. Zipformer shows live words. Parakeet, Orukeet, and Whisper produce final transcripts."
        actions={installedCount(visibleListening)}
      >
        <Facts>
          <Fact label="Language" stack>
            <div className="voice-inline-actions">
              <Selector aria-label="Listening model language" value={listeningLanguage} disabled={!models}
                searchPlaceholder="Search languages…" emptyMessage="No matching languages."
                options={[{ value: '', label: 'All languages' }, ...languageOptions]}
                onChange={(language) => {
                  setListeningLanguage(language)
                  if (!language) setRecommendedOnly(false)
                }} />
              <label className="voice-choice voice-row-hint">
                <ShadcnCheckbox aria-label="Setup suggestions only" checked={recommendedOnly}
                  disabled={!listeningLanguage} onCheckedChange={setRecommendedOnly} />
                Setup suggestions only
              </label>
            </div>
          </Fact>
        </Facts>
        {!models ? (
          <PanelBody>
            <LoadingRows rows={2} />
          </PanelBody>
        ) : visibleListening.length > 0 ? (
          renderModels(visibleListening, 'Listening models')
        ) : (
          <PanelEmpty
            title="No listening models available"
            description={listeningLanguage ? 'Choose another language or clear the filter.' : 'The worker did not return any local speech-to-text models.'}
          />
        )}
      </SectionCard>

      <CustomModelsSection host={host} models={models?.custom_models ?? []}
        activePath={report?.stt.backend === 'whisper_cpp' ? report.stt.model : undefined}
        onNotice={onNotice} onChanged={onChanged} />

      <SectionCard
        title={
          <span className="voice-choice">
            <Volume2 size={16} />
            Reading voices
          </span>
        }
        description="Text to speech for Read aloud and Voice chat; audio plays only in your browser. Choosing one changes only the read-aloud voice."
        actions={installedCount(reading)}
      >
        <PanelBody>
          <PiperLanguageFilter
            models={reading}
            value={piperLanguage}
            onChange={setPiperLanguage}
            disabled={models === null || busy !== null}
          />
        </PanelBody>
        {!models ? (
          <PanelBody>
            <LoadingRows rows={2} />
          </PanelBody>
        ) : visibleReading.length > 0 ? (
          renderModels(visibleReading, 'Reading models')
        ) : (
          <PanelEmpty
            title={piperLanguage.trim() ? 'No reading voices match this language' : 'No reading voices downloaded'}
            description={
              piperLanguage.trim()
                ? 'Try another language name or locale code. Your listening models are unaffected.'
                : 'Enter your language above, choose a Piper voice, then click Download. Nothing downloads automatically.'
            }
          />
        )}
      </SectionCard>

      <SectionCard title="Storage">
        <Facts>
          <Fact
            label="Directory"
            hint="Every file is checked against its SHA-256 before it is used; a failed download is discarded."
            stack
          >
            <span className="voice-mono voice-wrap">{models?.models_dir ?? report?.stt.models_dir}</span>
          </Fact>
        </Facts>
      </SectionCard>
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => {
          if (!open) setRemoving(null)
        }}
        title={removing ? `Remove ${removing.name}?` : 'Remove model?'}
        description={removingDescription}
        confirmLabel="Remove"
        onConfirm={() => {
          if (!removing || !fresh) return
          const target = removing
          setRemoving(null)
          run(target.id, modelsRemove(host.iii, { id: target.id }), `${target.id} was removed.`)
        }}
      />
    </>
  )
}
