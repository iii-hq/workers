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
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useState } from 'react'
import { modelsDownload, modelsList } from '../lib/client'
import { ModelDownload } from '../lib/ModelDownload'
import { PiperVoicePicker } from '../lib/PiperVoicePicker'
import { modelOptions } from '../lib/models'
import { useModelProgress } from '../lib/progress'
import { booleanAt, DEFAULTS, NONE, numberAt, setPath, stringAt } from '../lib/config'
import { routerModelOptions, useRouterSpeechModels } from '../lib/router'
import { OptionSelect } from '../ui/option-select'
import type { ModelInfo } from '../lib/types'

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

    const set = (path: readonly string[], next: JsonValue | undefined) => onChange(setPath(value, path, next))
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

    return (
      <>
        {downloadError ? <StatusPanel variant="alert" headline="Model download or catalog failed" detail={downloadError} /> : null}
        <SettingsSection
          title="Speech to text"
          description="Where spoken words become text. Bundled models and whisper.cpp run on this machine; remote engines send audio to their configured provider."
        >
          <SettingsList>
            <SettingsField
              label="Engine"
              description="Bundled local models, embedded whisper.cpp, a speech provider registered with llm-router, or an OpenAI-compatible audio server."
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
                  description="A speech-to-text model the router lists; its provider's key lives in the router's own settings. Empty lets the router pick."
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
                  description="BCP-47 tag sent with each request, for example en or hi. Empty lets the model detect it."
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
                  description="Re-decodes each sentence after you pause, adding punctuation and casing. This is the text you keep. None keeps only the live words. Downloads use the saved models directory; save directory changes first."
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
                  description="Small streaming model that shows words as you speak and decides where a sentence ends."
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
                  description="Seconds of silence after speech before the sentence is committed. Lower feels snappier; higher tolerates thinking pauses."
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
                  description="Seconds before a sentence is committed even without a pause."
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
                  description="Seconds of silence that end an empty segment. Keep it above two seconds so the first words of a sentence are never cut."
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
                  description="CPU threads for the local models."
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
                  description="Leave empty for embedded Whisper. The stock name whisper-cli also uses the embedded runtime. To run an external program, enter its executable path or a custom command name."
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
                  description="Multilingual GGML weights. Larger models need more memory and processing time. Save changes to the models directory before you download."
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
                  description="An existing model file. Relative paths start at the Compose project directory. Custom paths are not downloaded or deleted by the worker."
                  renderControl={(c) => (
                    <Input id={c.id} value={whisperModel}
                      onChange={(raw) => set(['stt', 'whisper_cpp', 'model'], raw)} preserveCase />
                  )}
                /> : null}
                <SettingsField
                  label="Compute device"
                  description="For embedded Whisper, Auto prefers Vulkan on Linux or Metal on macOS and uses CPU when GPU acceleration is unavailable."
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
                  description="ISO 639-1 code such as pt, or auto to detect the language. A request can override this value."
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
                  description="Maximum seconds allowed for one Whisper transcription."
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
                  description="CPU threads used for Whisper transcription."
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
                  description="The API root, for example https://api.openai.com/v1 or http://127.0.0.1:8000/v1."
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
                  description="Bearer token. ${OPENAI_API_KEY} reads it from the engine's environment. Leave empty for servers that need none."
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
                  description="ISO 639-1 code sent with each request; empty lets the server detect it."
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
          </SettingsList>
        </SettingsSection>

        <SettingsSection
          title="Clean-up"
          description="When a dictation stops, a language model rewrites the transcript into what you meant: grammar, punctuation, misheard words and pronouns fixed, fillers and false starts gone. Your words and meaning stay. The raw text is kept if the model is slow or unavailable."
        >
          <SettingsList>
            <SettingsField
              label="Clean up dictation"
              description="Runs through llm-router with the provider keys already in Settings."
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
                  description="provider::model as llm-router lists it. Empty uses the default model of the first configured provider. A small fast model keeps the pause after you stop short."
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
                  description="Names, product terms, spellings and preferences the model should know, one per line. Example: “The product is iii, lowercase. I say ‘A D E’ for ADE.”"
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
                  description="Milliseconds the clean-up may take before the raw transcript is used instead."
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

        <SettingsSection title="Read aloud" description="How replies are spoken when you ask for it.">
          <SettingsList>
            <SettingsField
              label="Controls above the composer"
              description="Show Read aloud, Read selection and Voice chat in every chat's footer. The voice page keeps read-aloud either way."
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
              description="All engines return audio to the requesting browser. Local synthesis uses say (macOS) or espeak-ng (Linux) on the worker without playing on the server."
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
                <SettingsField label="Neural voice" description="Enter your language, choose a matching voice, then download it. Piper generates audio on the worker for your browser. Downloads use the saved models directory; save directory changes first."
                  renderControl={(c) => <PiperVoicePicker controlId={c.id} models={models}
                    selected={stringAt(value, ['tts', 'piper', 'model'], DEFAULTS.piperModel)}
                    disabled={downloading !== null} busyId={downloading} progress={progress}
                    onSelect={(next) => set(['tts', 'piper', 'model'], next)} onDownload={downloadModel} />} />
                <SettingsField label="Processing device" description="Auto requests NVIDIA CUDA first and falls back to CPU. GPU needs a compatible driver, CUDA/cuDNN and onnxruntime-gpu in Piper's environment; nothing is installed automatically. This does not change the voice or your listening models."
                  renderControl={(c) => <OptionSelect id={c.id}
                    value={stringAt(value, ['tts', 'piper', 'device'], DEFAULTS.piperDevice)}
                    onChange={(next) => set(['tts', 'piper', 'device'], next)}
                    options={[
                      { value: 'auto', label: 'Automatic · prefer GPU, fall back to CPU' },
                      { value: 'cpu', label: 'CPU only' },
                    ]} />} />
                <SettingsField label="Piper executable" description="Install piper-tts on the worker. Use an absolute executable path if it is not on the worker's PATH."
                  renderControl={(c) => <Input id={c.id} value={stringAt(value, ['tts', 'piper', 'command'], DEFAULTS.piperCommand)}
                    onChange={(raw) => set(['tts', 'piper', 'command'], raw)} preserveCase />} />
              </>
            ) : null}
            {ttsBackend === 'router' ? (
              <>
                <SettingsField
                  label="Model"
                  description="A text-to-speech model the router lists. Empty lets the router pick."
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
                  description="A voice id or name as the provider knows it (for ElevenLabs, a voice on the account such as George). Empty uses the provider's default."
                  renderControl={(c) => (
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
                  description="What the browser receives. mp3 works everywhere."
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
                  description="A voice name the command knows (say -v, espeak-ng -v). Empty uses the system default."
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
                  description="Words per minute. 0 uses the command's default."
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
                description="Characters one read-aloud call will speak."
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

        <SettingsSection title="Storage and limits">
          <SettingsList>
            <SettingsField
              label="Models directory"
              description="Where downloaded models live. Relative paths resolve against the project directory."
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
              label="Largest inline audio file"
              description="Megabytes accepted by voice::transcribe when the file is sent inline; larger files are passed by path."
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
              description="Across every caller at once."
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
              description="Seconds without audio before the worker closes a dictation session."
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
