/**
 * The voice worker's configuration form, registered through
 * `host.configForms` and rendered inside global Settings. It edits the
 * working draft via `onChange`; dirty tracking, save/reset and error
 * mapping stay host-owned (the console's save bar drives
 * `configuration::set`). Every field of WorkerConfig (voice/src/config.rs)
 * is here in plain words, grouped as a person thinks about it: which
 * speech model, how sentences end, how replies are read, and limits.
 */

import type { Host } from '@iii-dev/console-ui'
import {
  type ConfigFormProps,
  Input,
  type JsonValue,
  SettingsField,
  SettingsList,
  SettingsSection,
  ShadcnTextarea,
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useState } from 'react'
import { type Choices, choicesList } from '../lib/choices'
import { modelsDownload, modelsList } from '../lib/client'
import { ModelDownload } from '../lib/ModelDownload'
import { PiperVoicePicker } from '../lib/PiperVoicePicker'
import { modelOptions } from '../lib/models'
import { useModelProgress } from '../lib/progress'
import { VoicePicker } from '../lib/VoicePicker'
import { booleanAt, DEFAULTS, folderLines, getPath, NONE, numberAt, stringAt } from '../lib/config'
import { routerModelOptions, useRouterSpeechModels } from '../lib/router'
import { OptionSelect } from '../ui/option-select'
import type { ModelInfo } from '../lib/types'
import { DictionaryWorker, editVoiceSetting, type InvalidWorker } from './DictionaryWorker'

function describeModel(m: ModelInfo): string {
  return `${m.name} · ${formatBytes(m.size_bytes)} · ${m.installed ? 'installed' : 'not downloaded'}`
}

export function createVoiceConfigForm(host: Host) {
  return function VoiceConfigForm(props: ConfigFormProps) {
    const { value, onChange } = props
    const [models, setModels] = useState<ModelInfo[] | null>(null)
    const [downloading, setDownloading] = useState<string | null>(null)
    const [downloadError, setDownloadError] = useState<string | null>(null)
    const refreshModels = useCallback(() => {
      void modelsList(host.iii).then((res) => setModels(res.models))
        .catch((err) => setDownloadError(errorMessage(err)))
    }, [])
    const progress = useModelProgress(host, refreshModels)
    const downloadModel = (id: string) => {
      setDownloading(id)
      setDownloadError(null)
      void modelsDownload(host.iii, { id })
        .then(() => modelsList(host.iii))
        .then((res) => setModels(res.models))
        .catch((err) => setDownloadError(errorMessage(err)))
        .finally(() => setDownloading(null))
    }
    const downloadControl = (id: string) => {
      const model = models?.find((m) => m.id === id)
      if (!model) return null
      return <ModelDownload model={model} progress={progress[id]} busy={downloading === id}
        disabled={downloading !== null} onDownload={() => downloadModel(id)} />
    }

    useEffect(() => {
      let cancelled = false
      modelsList(host.iii)
        .then((res) => {
          if (!cancelled) setModels(res.models)
        })
        .catch((err) => {
          if (!cancelled) {
            setModels([])
            setDownloadError(errorMessage(err))
          }
        })
      return () => {
        cancelled = true
      }
    }, [])

    const [invalidWorker, setInvalidWorker] = useState<InvalidWorker | null>(null)
    const draft = { value, onChange, invalid: invalidWorker, onInvalid: setInvalidWorker }
    const set = (path: readonly string[], next: JsonValue | undefined) => editVoiceSetting(draft, path, next)
    const exclusions = getPath(value, ['stt', 'names_leave_out'])
    const [editing, setEditing] = useState<{ saved: JsonValue | undefined; raw: string }>()
    const folderText = editing && editing.saved === exclusions
      ? editing.raw
      : Array.isArray(exclusions) ? exclusions.join('\n') : ''
    const setNumber = (path: readonly string[], raw: string, integer: boolean, min = 0) => {
      if (raw.trim() === '') {
        set(path, undefined)
        return
      }
      const n = Number(raw)
      if (!Number.isFinite(n) || n < min || (integer && !Number.isInteger(n))) return
      set(path, n)
    }
    const [drafts, setDrafts] = useState<Record<string, string>>({})
    const numberField = (path: readonly string[], fallback: number, integer: boolean, min = 0) => {
      const key = path.join('.')
      return {
        value: drafts[key] ?? String(numberAt(value, path, fallback)),
        onChange: (raw: string) => {
          setDrafts((current) => ({ ...current, [key]: raw }))
          setNumber(path, raw, integer, min)
        },
        onBlur: () => {
          setDrafts((current) => {
            if (!(key in current)) return current
            const { [key]: _committed, ...rest } = current
            return rest
          })
        },
      }
    }

    const sttBackend = stringAt(value, ['stt', 'backend'], DEFAULTS.sttBackend)
    const cleanupEnabled = booleanAt(value, ['stt', 'cleanup', 'enabled'], DEFAULTS.cleanupEnabled)
    const ttsBackend = stringAt(value, ['tts', 'backend'], DEFAULTS.ttsBackend)
    const finalModel = stringAt(value, ['stt', 'final_model'], DEFAULTS.finalModel)
    const liveModel = stringAt(value, ['stt', 'model'], DEFAULTS.model)
    const offline = (models ?? []).filter((m) => m.kind === 'offline_nemo_transducer')
    const streaming = (models ?? []).filter((m) => m.kind === 'streaming_transducer')
    const whisper = (models ?? []).filter((m) => m.kind === 'whisper_ggml')
    const whisperModel = stringAt(value, ['stt', 'whisper_cpp', 'model'], DEFAULTS.whisperCppModel)
    const customWhisper = models !== null && !whisper.some((m) => m.id === whisperModel)
    const routerStt = useRouterSpeechModels(host.iii, 'stt', sttBackend === 'router')
    const routerTts = useRouterSpeechModels(host.iii, 'tts', ttsBackend === 'router')
    const [choices, setChoices] = useState<Choices | null>(null)
    useEffect(() => {
      if (ttsBackend !== 'router') return
      let cancelled = false
      choicesList(host.iii).then((next) => { if (!cancelled) setChoices(next) }).catch(() => undefined)
      return () => { cancelled = true }
    }, [ttsBackend])
    // The service that reads with the model of this draft; without a model, the one that reads now.
    const routerModel = stringAt(value, ['tts', 'router', 'model'])
    const services = choices?.reading.options.filter((option) => option.kind === 'service' && option.ready) ?? []
    const routerService = routerModel
      ? services.find((option) => option.models?.some((model) => routerModel.endsWith(`::${model.id}`)))
      : (services.find((option) => option.id === choices?.reading.chosen) ?? services[0])

    return (
      <>
        {downloadError ? <StatusPanel variant="alert" headline="Couldn't load or download models" detail={downloadError} /> : null}
        <SettingsSection
          title="Speech to text"
          description="Local engines keep your audio on this machine."
        >
          <SettingsList>
            <SettingsField
              label="Engine"
              renderControl={(c) => (
                <OptionSelect
                  id={c.id}
                  value={sttBackend}
                  onChange={(next) => set(['stt', 'backend'], next)}
                  options={[
                    { value: 'local', label: 'Bundled local models' },
                    { value: 'whisper_cpp', label: 'whisper.cpp on this machine' },
                    { value: 'router', label: 'A speech provider through llm-router' },
                    { value: 'openai', label: 'OpenAI-compatible endpoint' },
                  ]}
                />
              )}
            />
            {sttBackend === 'router' ? (
              <>
                <SettingsField
                  label="Model"
                  description="Keys live in LLM Router. Empty lets it pick."
                  renderControl={(c) => (
                    <OptionSelect
                      id={c.id}
                      value={stringAt(value, ['stt', 'router', 'model'])}
                      onChange={(next) => set(['stt', 'router', 'model'], next)}
                      aria-busy={routerStt.models === null}
                      options={routerModelOptions(routerStt.models, stringAt(value, ['stt', 'router', 'model']))}
                    />
                  )}
                />
                <SettingsField
                  label="Language hint"
                  description="BCP-47 tag, like en or hi. Empty detects it."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'router', 'language'])}
                      onChange={(raw) => set(['stt', 'router', 'language'], raw)}
                    />
                  )}
                />
              </>
            ) : null}
            {sttBackend === 'local' ? (
              <>
                <SettingsField
                  label="Accurate model"
                  description="Adds punctuation and casing after each pause. Save directory changes before downloading."
                  renderControl={(c) => (
                    <span className="voice-choice">
                    <OptionSelect
                      id={c.id}
                      value={finalModel === '' ? NONE : finalModel}
                      onChange={(next) => set(['stt', 'final_model'], next === NONE ? '' : next)}
                      aria-busy={models === null}
                      options={[
                        ...offline.map((m) => ({ value: m.id, label: m.id, description: describeModel(m) })),
                        ...(offline.some((m) => m.id === finalModel) || finalModel === ''
                          ? []
                          : [{ value: finalModel, label: finalModel }]),
                        { value: NONE, label: 'None: live words only', description: 'Fast, no punctuation' },
                      ]}
                    />
                    {downloadControl(finalModel)}
                    </span>
                  )}
                />
                <SettingsField
                  label="Live model"
                  description="Shows words as you speak."
                  renderControl={(c) => (
                    <span className="voice-choice">
                    <OptionSelect
                      id={c.id}
                      value={liveModel}
                      onChange={(next) => set(['stt', 'model'], next)}
                      aria-busy={models === null}
                      options={[
                        ...streaming.map((m) => ({ value: m.id, label: m.id, description: describeModel(m) })),
                        ...(streaming.some((m) => m.id === liveModel) ? [] : [{ value: liveModel, label: liveModel }]),
                      ]}
                    />
                    {downloadControl(liveModel)}
                    </span>
                  )}
                />
                <SettingsField
                  label="Pause that ends a sentence"
                  description="Seconds. Lower feels snappier; higher allows thinking pauses."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="0.1"
                      min="0.2"
                      {...numberField(['stt', 'silence_after_speech_secs'], DEFAULTS.silenceAfterSpeech, false, 0.2)}
                    />
                  )}
                />
                <SettingsField
                  label="Longest sentence"
                  description="Seconds before a sentence ends without a pause."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="1"
                      min="2"
                      {...numberField(['stt', 'max_utterance_secs'], DEFAULTS.maxUtterance, false, 2)}
                    />
                  )}
                />
                <SettingsField
                  label="Silence before any speech"
                  description="Seconds. Keep above 2 so first words aren't cut."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="0.1"
                      min="1"
                      {...numberField(['stt', 'silence_without_speech_secs'], DEFAULTS.silenceWithoutSpeech, false, 1)}
                    />
                  )}
                />
                <SettingsField
                  label="Decoder threads"
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="1"
                      min="1"
                      {...numberField(['stt', 'num_threads'], DEFAULTS.numThreads, true, 1)}
                    />
                  )}
                />
              </>
            ) : null}
            {sttBackend === 'whisper_cpp' ? (
              <>
                <SettingsField
                  label="External command (optional)"
                  description="Empty uses built-in Whisper. Enter a path to run your own."
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'whisper_cpp', 'command'], DEFAULTS.whisperCppCommand)}
                      onChange={(raw) => set(['stt', 'whisper_cpp', 'command'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Whisper model"
                  description="Bigger models need more memory and time. Save directory changes before downloading."
                  renderControl={(c) => (
                    <span className="voice-choice">
                      <OptionSelect id={c.id} value={customWhisper ? '__custom__' : whisperModel}
                        disabled={models === null || downloading !== null}
                        onChange={(next) => set(['stt', 'whisper_cpp', 'model'], next === '__custom__' ? '' : next)}
                        options={[
                          ...modelOptions(whisper, ''),
                          { value: '__custom__', label: 'Custom GGML file path' },
                        ]} />
                      {downloadControl(whisperModel)}
                    </span>
                  )}
                />
                {customWhisper ? <SettingsField
                  label="GGML model path"
                  description="An existing model file. Relative paths start at the project folder."
                  renderControl={(c) => (
                    <Input id={c.id} value={whisperModel}
                      onChange={(raw) => set(['stt', 'whisper_cpp', 'model'], raw)} preserveCase />
                  )}
                /> : null}
                <SettingsField
                  label="Compute device"
                  description="Auto uses the GPU when it can."
                  controlSize="compact"
                  renderControl={(c) => (
                    <OptionSelect
                      id={c.id}
                      value={stringAt(value, ['stt', 'whisper_cpp', 'device'], DEFAULTS.whisperCppDevice)}
                      onChange={(next) => set(['stt', 'whisper_cpp', 'device'], next)}
                      options={[
                        { value: 'auto', label: 'Auto' },
                        { value: 'cpu', label: 'CPU' },
                      ]}
                    />
                  )}
                />
                <SettingsField
                  label="Language"
                  description="ISO 639-1 code like pt, or auto to detect."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'whisper_cpp', 'language'], DEFAULTS.whisperCppLanguage)}
                      onChange={(raw) => set(['stt', 'whisper_cpp', 'language'], raw)}
                    />
                  )}
                />
                <SettingsField
                  label="Transcription timeout"
                  description="Most seconds one transcription may take."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="1"
                      min="1"
                      {...numberField(
                        ['stt', 'whisper_cpp', 'timeout_secs'],
                        DEFAULTS.whisperCppTimeoutSecs,
                        true,
                        1,
                      )}
                    />
                  )}
                />
                <SettingsField
                  label="Decoder threads"
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="1"
                      min="1"
                      {...numberField(['stt', 'num_threads'], DEFAULTS.numThreads, true, 1)}
                    />
                  )}
                />
              </>
            ) : null}
            {sttBackend === 'openai' ? (
              <>
                <SettingsField
                  label="Base URL"
                  description="For example https://api.openai.com/v1."
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'openai', 'base_url'], DEFAULTS.openaiBaseUrl)}
                      onChange={(raw) => set(['stt', 'openai', 'base_url'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="API key"
                  description="${OPENAI_API_KEY} reads it from the environment. Empty if not needed."
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="password"
                      value={stringAt(value, ['stt', 'openai', 'api_key'])}
                      onChange={(raw) => set(['stt', 'openai', 'api_key'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Model"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'openai', 'model'], DEFAULTS.openaiSttModel)}
                      onChange={(raw) => set(['stt', 'openai', 'model'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Language hint"
                  description="ISO 639-1 code. Empty detects it."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'openai', 'language'])}
                      onChange={(raw) => set(['stt', 'openai', 'language'], raw)}
                    />
                  )}
                />
              </>
            ) : null}
            <SettingsField
              label="Listen for my names"
              description="Local speech services get project names and skill phrases. Local clean-up models get project names. Dictionary words can go to either service even when remote. ElevenLabs charges 20% more for recordings with terms."
              controlSize="compact"
              renderControl={(c) => (
                <Switch
                  id={c.id}
                  checked={booleanAt(value, ['stt', 'listen_for_names'], false)}
                  // Off is stored as nothing: a Voice from before this setting refuses the key.
                  onChange={(event) => set(['stt', 'listen_for_names'], event.target.checked || undefined)}
                />
              )}
            />
            <SettingsField
              label="Allow names to leave this machine"
              description="Allow remote speech services to receive project names and skill phrases, and remote clean-up models to receive project names."
              controlSize="compact"
              renderControl={(c) => (
                <Switch
                  id={c.id}
                  checked={booleanAt(value, ['stt', 'names_may_leave'], false)}
                  onChange={(event) => set(['stt', 'names_may_leave'], event.target.checked || undefined)}
                />
              )}
            />
            <SettingsField
              label="Leave out projects in these folders"
              description="Enter one absolute folder per line. If any project folder is here or below it, Voice leaves out the project name everywhere."
              error={folderLines(folderText)?.some((folder) => !folder.startsWith('/')) ? 'Each folder must start with /.' : undefined}
              renderControl={(c) => (
                <ShadcnTextarea
                  id={c.id}
                  rows={3}
                  spellCheck={false}
                  value={folderText}
                  onChange={(event) => {
                    const raw = event.target.value
                    const saved = folderLines(raw)
                    setEditing({ saved, raw })
                    set(['stt', 'names_leave_out'], saved)
                  }}
                  onBlur={() => setEditing(undefined)}
                />
              )}
            />
          </SettingsList>
        </SettingsSection>

        <SettingsSection
          title="Clean-up"
          description="A model fixes grammar and fillers when you stop dictating."
        >
          <SettingsList>
            <SettingsField
              label="Clean up dictation"
              description="Sends the text and the hints to the model below, through your LLM Router providers. The sound is never sent to it."
              controlSize="compact"
              renderControl={(c) => (
                <Switch
                  id={c.id}
                  checked={cleanupEnabled}
                  onChange={(event) => set(['stt', 'cleanup', 'enabled'], event.target.checked)}
                />
              )}
            />
            {cleanupEnabled ? (
              <>
                <SettingsField
                  label="Model"
                  description="provider::model. A small, fast model keeps it quick."
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      placeholder="provider default"
                      value={stringAt(value, ['stt', 'cleanup', 'model'])}
                      onChange={(raw) => set(['stt', 'cleanup', 'model'], raw)}
                    />
                  )}
                />
                <SettingsField
                  label="Your vocabulary and style"
                  description="Names, terms and spellings to get right, one per line."
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['stt', 'cleanup', 'instructions'])}
                      onChange={(raw) => set(['stt', 'cleanup', 'instructions'], raw)}
                    />
                  )}
                />
                <SettingsField
                  label="Time limit"
                  description="Milliseconds before your raw text is used instead."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="500"
                      min="1000"
                      {...numberField(['stt', 'cleanup', 'timeout_ms'], DEFAULTS.cleanupTimeoutMs, true, 1000)}
                    />
                  )}
                />
              </>
            ) : null}
          </SettingsList>
        </SettingsSection>

        <SettingsSection title="Read aloud">
          <SettingsList>
            <SettingsField
              label="Controls above the composer"
              description="Shows read-aloud and voice chat buttons in every chat."
              controlSize="compact"
              renderControl={(c) => (
                <Switch
                  id={c.id}
                  checked={booleanAt(value, ['tts', 'chat_controls'], DEFAULTS.chatControls)}
                  onChange={(event) => set(['tts', 'chat_controls'], event.target.checked)}
                />
              )}
            />
            <SettingsField
              label="Engine"
              renderControl={(c) => (
                <OptionSelect
                  id={c.id}
                  value={ttsBackend}
                  onChange={(next) => set(['tts', 'backend'], next)}
                  options={[
                    { value: 'piper', label: 'Piper · natural local voice' },
                    { value: 'host', label: 'System voice · basic / robotic' },
                    { value: 'router', label: 'A speech provider through llm-router' },
                    { value: 'openai', label: 'OpenAI-compatible endpoint' },
                    { value: 'off', label: 'Off' },
                  ]}
                />
              )}
            />
            {ttsBackend === 'piper' ? (
              <>
                <SettingsField label="Neural voice" description="Pick your language and a voice, then download it. Save directory changes first."
                  renderControl={(c) => <PiperVoicePicker controlId={c.id} models={models}
                    selected={stringAt(value, ['tts', 'piper', 'model'], DEFAULTS.piperModel)}
                    disabled={downloading !== null} busyId={downloading} progress={progress}
                    onSelect={(next) => set(['tts', 'piper', 'model'], next)} onDownload={downloadModel} />} />
                <SettingsField label="Processing device" description="Auto tries an NVIDIA GPU, then CPU. You install CUDA yourself."
                  renderControl={(c) => <OptionSelect id={c.id}
                    value={stringAt(value, ['tts', 'piper', 'device'], DEFAULTS.piperDevice)}
                    onChange={(next) => set(['tts', 'piper', 'device'], next)}
                    options={[
                      { value: 'auto', label: 'Automatic · prefer GPU, fall back to CPU' },
                      { value: 'cpu', label: 'CPU only' },
                    ]} />} />
                <SettingsField label="Piper executable" description="Install piper-tts first. Use a full path if it isn't on PATH."
                  renderControl={(c) => <Input id={c.id} value={stringAt(value, ['tts', 'piper', 'command'], DEFAULTS.piperCommand)}
                    onChange={(raw) => set(['tts', 'piper', 'command'], raw)} preserveCase />} />
              </>
            ) : null}
            {ttsBackend === 'router' ? (
              <>
                <SettingsField
                  label="Model"
                  description="Empty lets LLM Router pick."
                  renderControl={(c) => (
                    <OptionSelect
                      id={c.id}
                      value={stringAt(value, ['tts', 'router', 'model'])}
                      onChange={(next) => set(['tts', 'router', 'model'], next)}
                      aria-busy={routerTts.models === null}
                      options={routerModelOptions(routerTts.models, stringAt(value, ['tts', 'router', 'model']))}
                    />
                  )}
                />
                <SettingsField
                  label="Voice"
                  description={routerService?.voices === 'list'
                    ? 'Your own voices come first. Empty uses the default.'
                    : 'The id of a voice of this service. Empty uses the default.'}
                  renderControl={(c) => routerService?.voices === 'list' ? (
                    <VoicePicker
                      id={c.id}
                      iii={host.iii}
                      option={routerService.id}
                      service={routerService.name}
                      model={routerModel.split('::')[1]}
                      value={stringAt(value, ['tts', 'router', 'voice'])}
                      name={routerService.voice?.name}
                      onChange={(voice) => set(['tts', 'router', 'voice'], voice)}
                    />
                  ) : (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['tts', 'router', 'voice'])}
                      onChange={(raw) => set(['tts', 'router', 'voice'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Audio format"
                  description="mp3 works everywhere."
                  controlSize="compact"
                  renderControl={(c) => (
                    <OptionSelect
                      id={c.id}
                      value={stringAt(value, ['tts', 'router', 'format'], DEFAULTS.routerFormat)}
                      onChange={(next) => set(['tts', 'router', 'format'], next)}
                      options={[
                        { value: 'mp3', label: 'mp3' },
                        { value: 'wav', label: 'wav' },
                        { value: 'opus', label: 'opus' },
                      ]}
                    />
                  )}
                />
              </>
            ) : null}
            {ttsBackend === 'host' ? (
              <>
                <SettingsField
                  label="Voice"
                  description="A name from say -v or espeak-ng -v. Empty uses the default."
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['tts', 'voice'])}
                      onChange={(raw) => set(['tts', 'voice'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Speaking rate"
                  description="Words per minute. 0 uses the default."
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="number"
                      step="10"
                      min="0"
                      {...numberField(['tts', 'rate_wpm'], 0, true, 0)}
                    />
                  )}
                />
              </>
            ) : null}
            {ttsBackend === 'openai' ? (
              <>
                <SettingsField
                  label="Base URL"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['tts', 'openai', 'base_url'], DEFAULTS.openaiBaseUrl)}
                      onChange={(raw) => set(['tts', 'openai', 'base_url'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="API key"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      type="password"
                      value={stringAt(value, ['tts', 'openai', 'api_key'])}
                      onChange={(raw) => set(['tts', 'openai', 'api_key'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Model"
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['tts', 'openai', 'model'], DEFAULTS.openaiTtsModel)}
                      onChange={(raw) => set(['tts', 'openai', 'model'], raw)}
                      preserveCase
                    />
                  )}
                />
                <SettingsField
                  label="Voice"
                  controlSize="compact"
                  renderControl={(c) => (
                    <Input
                      id={c.id}
                      value={stringAt(value, ['tts', 'openai', 'voice'], DEFAULTS.openaiTtsVoice)}
                      onChange={(raw) => set(['tts', 'openai', 'voice'], raw)}
                      preserveCase
                    />
                  )}
                />
              </>
            ) : null}
            {ttsBackend !== 'off' ? (
              <SettingsField
                label="Longest text per request"
                description="Most characters read in one go."
                controlSize="compact"
                renderControl={(c) => (
                  <Input
                    id={c.id}
                    type="number"
                    step="100"
                    min="1"
                    {...numberField(['tts', 'max_speak_chars'], DEFAULTS.maxSpeakChars, true, 1)}
                  />
                )}
              />
            ) : null}
          </SettingsList>
        </SettingsSection>

        <SettingsSection title="Dictionary">
          <SettingsList>
            <DictionaryWorker {...draft} />
          </SettingsList>
        </SettingsSection>

        <SettingsSection title="Storage and limits">
          <SettingsList>
            <SettingsField
              label="Models directory"
              description="Relative paths start at the project folder."
              renderControl={(c) => (
                <Input
                  id={c.id}
                  value={stringAt(value, ['models_dir'], DEFAULTS.modelsDir)}
                  onChange={(raw) => set(['models_dir'], raw)}
                  preserveCase
                />
              )}
            />
            <SettingsField
              label="Free the memory of unused models"
              description="Minutes without use. The next sentence waits for the model to load again. 0 keeps them."
              controlSize="compact"
              renderControl={(c) => (
                <Input
                  id={c.id}
                  type="number"
                  step="1"
                  min="0"
                  {...numberField(['unload_after_minutes'], DEFAULTS.unloadAfterMinutes, true, 0)}
                />
              )}
            />
            <SettingsField
              label="Largest inline audio file"
              description="Megabytes. Bigger files are passed by path."
              controlSize="compact"
              renderControl={(c) => (
                <Input
                  id={c.id}
                  type="number"
                  step="1"
                  min="1"
                  value={
                    drafts.max_audio_bytes ??
                    String(Math.round(numberAt(value, ['max_audio_bytes'], DEFAULTS.maxAudioBytes) / (1024 * 1024)))
                  }
                  onChange={(raw) => {
                    setDrafts((current) => ({ ...current, max_audio_bytes: raw }))
                    const mb = Number(raw)
                    if (raw.trim() === '') set(['max_audio_bytes'], undefined)
                    else if (Number.isInteger(mb) && mb >= 1) set(['max_audio_bytes'], mb * 1024 * 1024)
                  }}
                  onBlur={() =>
                    setDrafts((current) => {
                      const { max_audio_bytes: _committed, ...rest } = current
                      return rest
                    })
                  }
                />
              )}
            />
            <SettingsField
              label="Open dictation sessions"
              description="Most open at once, across all callers."
              controlSize="compact"
              renderControl={(c) => (
                <Input
                  id={c.id}
                  type="number"
                  step="1"
                  min="1"
                  {...numberField(['max_sessions'], DEFAULTS.maxSessions, true, 1)}
                />
              )}
            />
            <SettingsField
              label="Idle session timeout"
              description="Seconds without audio before a session closes."
              controlSize="compact"
              renderControl={(c) => (
                <Input
                  id={c.id}
                  type="number"
                  step="10"
                  min="10"
                  {...numberField(['session_idle_secs'], DEFAULTS.sessionIdleSecs, true, 10)}
                />
              )}
            />
          </SettingsList>
        </SettingsSection>
      </>
    )
  }
}
