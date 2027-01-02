import { type Host, ShadcnButton, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { Check, Download, Mic, Square } from '@iii-workers/icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { type CaptureHandle, startCapture } from '../lib/capture'
import { megabytes } from '../lib/choices'
import { detectSetupLanguage, modelsDownload } from '../lib/client'
import { asObject, patchConfig } from '../lib/config'
import { base64FromInt16 } from '../lib/format'
import { LiveWaveform } from '../lib/live-waveform'
import { percent, type ProgressById } from '../lib/progress'
import {
  setupReplacesReadAloud,
  type VoiceSetupPlan,
  voiceSetupConfig,
  voiceSetupPlan,
  voiceSetupTranscriptionOptions,
} from '../lib/setup'
import type { ModelInfo } from '../lib/types'
import { Fact, Facts, PanelBody, SectionCard, useVoiceFresh } from './shared'

const RECORDING_SECONDS = 10
const SAMPLE_RATE = 16000
const MIN_SAMPLES = 2 * SAMPLE_RATE

type Step =
  | { phase: 'idle' | 'opening' | 'recording' | 'detecting' }
  | { phase: 'recommended'; plan: VoiceSetupPlan }
  | { phase: 'installing'; plan: VoiceSetupPlan; installing?: ModelInfo }
  | { phase: 'done'; plan: VoiceSetupPlan }
  | { phase: 'error'; message: string; plan?: VoiceSetupPlan }

export function SetupSection({ host, models, liveModel, setUp, readAloud, progress, microphoneBusy, onChanged, onContinue }: {
  host: Host
  models: readonly ModelInfo[] | null
  liveModel: string
  /** Voice already works (this setup, or models chosen by hand). */
  setUp: boolean
  /** The read-aloud backend configured now. */
  readAloud: string
  progress: ProgressById
  microphoneBusy: boolean
  onChanged: () => void
  onContinue: () => void
}) {
  const fresh = useVoiceFresh()
  const [step, setStep] = useState<Step>({ phase: 'idle' })
  const [canFinish, setCanFinish] = useState(false)
  const transcriptionGroup = useId()
  const active = useRef<AbortController | null>(null)
  const capture = useRef<CaptureHandle | null>(null)
  const finishRecording = useRef<(() => void) | null>(null)
  const timer = useRef<number | undefined>(undefined)
  const getAnalyser = useCallback(() => capture.current?.analyser ?? null, [])

  const cancel = useCallback(() => {
    active.current?.abort()
    active.current = null
    window.clearTimeout(timer.current)
    finishRecording.current = null
    const handle = capture.current
    capture.current = null
    if (handle) void handle.stop().catch(() => undefined)
  }, [])
  useEffect(() => cancel, [cancel, host.iii])

  const install = async (run: AbortController, plan: VoiceSetupPlan) => {
    try {
      for (const model of [plan.transcription, plan.live, plan.piper]) {
        run.signal.throwIfAborted()
        if (!model || modelIsInstalled(model)) continue
        setStep({ phase: 'installing', plan, installing: model })
        const result = await modelsDownload(host.iii, { id: model.id })
        if (!result.installed) throw new Error(`Could not install ${model.name}.`)
      }
      run.signal.throwIfAborted()
      setStep({ phase: 'installing', plan })
      // The read-aloud engine may have changed since the recommendation: report what was applied.
      let applied = plan
      await patchConfig(host.iii, (current) => {
        run.signal.throwIfAborted()
        applied = plan.piper && !setupReplacesReadAloud(asObject(current.tts).backend)
          ? { ...plan, piper: undefined, keepsReadAloud: true }
          : plan
        return voiceSetupConfig(current, plan)
      })
      if (!run.signal.aborted) {
        setStep({ phase: 'done', plan: applied })
        onChanged()
      }
    } catch (err) {
      if (!run.signal.aborted) setStep({ phase: 'error', message: errorMessage(err), plan })
    } finally {
      if (active.current === run) active.current = null
    }
  }

  const record = async () => {
    if (active.current || !models || microphoneBusy) return
    const needsDetector = models.some((model) => model.id === 'whisper-tiny' && !model.installed)
    const run = new AbortController()
    active.current = run
    setCanFinish(false)
    setStep({ phase: 'opening' })
    const samples = new Int16Array(RECORDING_SECONDS * SAMPLE_RATE)
    let count = 0
    const fail = (err: unknown) => {
      if (run.signal.aborted) return
      active.current = null
      setStep({ phase: 'error', message: errorMessage(err) })
    }

    try {
      const handle = await startCapture({ onChunk: ({ pcm16 }) => {
        if (run.signal.aborted) return
        const chunk = pcm16.subarray(0, samples.length - count)
        samples.set(chunk, count)
        const reachedMinimum = count < MIN_SAMPLES && count + chunk.length >= MIN_SAMPLES
        count += chunk.length
        if (reachedMinimum) setCanFinish(true)
      } })
      if (run.signal.aborted) {
        await handle.stop()
        return
      }
      capture.current = handle
      const finish = async () => {
        finishRecording.current = null
        window.clearTimeout(timer.current)
        capture.current = null
        setStep({ phase: 'detecting' })
        try {
          await handle.stop()
          run.signal.throwIfAborted()
          const result = await detectSetupLanguage(host.iii, base64FromInt16(samples.subarray(0, count)), needsDetector)
          run.signal.throwIfAborted()
          const plan = voiceSetupPlan(result, models, liveModel, navigator.languages, readAloud)
          setStep({ phase: 'recommended', plan })
          active.current = null
        } catch (err) {
          fail(err)
        }
      }
      finishRecording.current = () => void finish()
      timer.current = window.setTimeout(() => finishRecording.current?.(), RECORDING_SECONDS * 1000)
      setStep({ phase: 'recording' })
    } catch (err) {
      fail(err)
    }
  }

  const download = (plan: VoiceSetupPlan) => {
    if (active.current) return
    const run = new AbortController()
    active.current = run
    void install(run, plan)
  }

  const plan = 'plan' in step ? step.plan : undefined
  const detectionModel = models?.find((model) => model.id === 'whisper-tiny')
  const modelIsInstalled = (model: ModelInfo) => models?.find((entry) => entry.id === model.id)?.installed ?? model.installed
  const installing = step.phase === 'installing' ? step.installing : undefined
  const downloading = installing ?? (step.phase === 'detecting' && !detectionModel?.installed ? detectionModel : undefined)
  const downloadPercent = downloading ? percent(progress[downloading.id]) : null
  const showStart = step.phase === 'idle' || step.phase === 'recommended' || step.phase === 'error' || step.phase === 'done'
  const canChoose = step.phase === 'recommended' || step.phase === 'error'
  const recording = step.phase === 'recording'
  const needsDownload = plan && [plan.transcription, plan.live, plan.piper].some((model) => model && !modelIsInstalled(model))
  const language = plan && (new Intl.DisplayNames(['en'], { type: 'language' }).of(plan.language) ?? plan.language)
  const modelHint = (model: ModelInfo) => modelIsInstalled(model) || step.phase === 'done'
    ? 'Installed'
    : formatBytes(model.size_bytes)

  return (
    <SectionCard title="Find a model for your language" description="Say a sentence, and see which models of this engine know your language.">
      {!showStart ? <span hidden data-unmount-when-left="" /> : null}
      {step.phase !== 'recommended' ? <PanelBody>
        <div aria-live="polite" aria-atomic="true">
          {step.phase === 'idle' && setUp ? <StatusPanel variant="success" headline="Voice is already set up"
            detail="Record a sample only to look for models of another language." /> : null}
          {step.phase === 'idle' ? <p className="voice-row-hint">
            Say a full sentence when the microphone opens. Voice processes the sample on the worker.
            {detectionModel && !detectionModel.installed ? ` Telling the language takes a model of ${megabytes(detectionModel.size_bytes)}, downloaded the first time.` : ''}
          </p> : null}
          {step.phase === 'opening' ? <p className="voice-row-label">Waiting for the microphone…</p> : null}
          {recording ? <p className="voice-row-label">Listening for up to {RECORDING_SECONDS} seconds…</p> : null}
          {downloading ? <p className="voice-row-label">
            {`Downloading ${installing ? downloading.name : 'the language detector'}${downloadPercent === null ? '…' : ` · ${downloadPercent}%`}`}
          </p> : null}
          {step.phase === 'detecting' && !downloading ? <p className="voice-row-label">Detecting your language…</p> : null}
          {step.phase === 'installing' && !downloading ? <p className="voice-row-label">Saving your Voice settings…</p> : null}
        </div>
        {downloading ? <progress className="voice-setup-progress" aria-label={`Download progress for ${downloading.name}`} max={100} value={downloadPercent ?? undefined} /> : null}
        {recording ? <LiveWaveform active getAnalyser={getAnalyser} className="voice-setup-waveform" /> : null}
        {step.phase === 'error' ? <StatusPanel variant="alert" headline="Setup could not finish" detail={step.message} /> : null}
        {step.phase === 'done' ? <StatusPanel variant="success" headline="Voice is ready" /> : null}
        {recording || step.phase === 'opening' ? <div className="voice-inline-actions">
          {recording ? <ShadcnButton disabled={!canFinish} onClick={() => finishRecording.current?.()}><Square /> Finish recording</ShadcnButton> : null}
          <ShadcnButton variant="ghost" onClick={() => { cancel(); setStep({ phase: 'idle' }) }}>Cancel</ShadcnButton>
        </div> : null}
      </PanelBody> : null}
      {plan ? <>
        <Facts><Fact label="Detected language">{language}</Fact></Facts>
        {canChoose ? <PanelBody>
          <fieldset className="voice-setup-models">
            <legend className="voice-row-label">Transcription model</legend>
            {voiceSetupTranscriptionOptions(models ?? [], plan.language).map(({ model, description }) => (
              <label className="voice-setup-model" key={model.id}>
                <input type="radio" name={transcriptionGroup} value={model.id} checked={plan.transcription.id === model.id}
                  onChange={() => setStep({ phase: 'recommended', plan: { ...plan, transcription: model } })} />
                <span className="voice-row-text">
                  <span className="voice-row-label">{model.name}</span>
                  <span className="voice-row-hint">
                    {description} · {formatBytes(model.size_bytes)}{modelIsInstalled(model) ? ' · Installed' : ''}
                  </span>
                </span>
              </label>
            ))}
          </fieldset>
        </PanelBody> : null}
        <Facts>
          {!canChoose ? <Fact label="Transcription model" hint={modelHint(plan.transcription)}>{plan.transcription.name}</Fact> : null}
          <Fact label="Live dictation model" hint={modelHint(plan.live)}>{plan.live.name}</Fact>
          <Fact label="Read aloud" hint={plan.piper ? modelHint(plan.piper) : 'Your read-aloud settings stay as they are.'}>
            {plan.piper?.name ?? (plan.keepsReadAloud ? 'Keeps your current voice' : plan.piperAvailable ? 'No Piper voice for this language' : 'Piper is unavailable on the worker')}
          </Fact>
        </Facts>
      </> : null}
      {showStart ? <PanelBody>
        <div className="voice-inline-actions">
          {step.phase === 'done' ? <ShadcnButton onClick={onContinue}><Check /> Open Dictate</ShadcnButton> : null}
          {plan && canChoose ? (
            <ShadcnButton disabled={!fresh} onClick={() => download(plan)}>
              <Download /> {needsDownload ? 'Download selected models' : 'Use selected models'}
            </ShadcnButton>
          ) : null}
          <ShadcnButton variant="outline" disabled={!fresh || !models || microphoneBusy} onClick={() => void record()}>
            <Mic /> {detectionModel && !detectionModel.installed
              ? `Download ${megabytes(detectionModel.size_bytes)} and record`
              : step.phase !== 'idle' ? 'Record again' : 'Record a sentence'}
          </ShadcnButton>
          {microphoneBusy ? <span className="voice-row-hint">Stop dictation before recording a sample.</span> : null}
        </div>
      </PanelBody> : null}
    </SectionCard>
  )
}
