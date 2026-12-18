import { DEFAULTS, type JsonObject, setPath } from './config'
import { isTranscriptionModel, supportsLanguage, useModelConfig } from './models'
import type { DoctorResponse, ModelInfo, SetupLanguageResponse } from './types'

/**
 * Whether Voice already works, by the guided setup or by hand. Models
 * picked in the Models section or the configuration count: without this,
 * someone who set Voice up there landed on Setup every time the page opened.
 * A fresh install (the default local models, not downloaded) does not.
 */
export function voiceIsSetUp(report: Pick<DoctorResponse, 'setup_completed' | 'stt'>): boolean {
  if (report.setup_completed) return true
  const { stt } = report
  // Dictation always streams through the local live model, whatever does the final pass.
  if (!stt.live_installed) return false
  switch (stt.backend) {
    case 'openai':
    case 'router':
      return true
    case 'whisper_cpp':
      return stt.installed
    default:
      // `off` is a live-only setup (no second pass), not a missing model;
      // `unknown` (a final model the catalog does not know) is not ready.
      return stt.final_state === 'off' || stt.final_state === 'installed' || stt.final_state === 'loaded'
  }
}

/**
 * Setup offers a Piper voice only over the default read-aloud (the system
 * voice) or another Piper voice. A provider or a local engine someone chose
 * stays: running Setup again used to swap it for Piper without saying so.
 */
export function setupReplacesReadAloud(backend: unknown): boolean {
  return backend === undefined || backend === null || backend === 'host' || backend === 'piper'
}

export interface VoiceSetupPlan {
  language: string
  transcription: ModelInfo
  live: ModelInfo
  piper?: ModelInfo
  piperAvailable: boolean
  /** The read-aloud engine already chosen stays; no Piper voice is offered. */
  keepsReadAloud?: boolean
}

const WHISPER_OPTIONS = [
  { id: 'whisper-base', description: 'Recommended' },
  { id: 'whisper-tiny', description: 'Smallest model' },
  { id: 'whisper-large-v3-turbo', description: 'Larger model' },
] as const

export function voiceSetupTranscriptionOptions(models: readonly ModelInfo[], language: string) {
  const supported = models.filter((model) => isTranscriptionModel(model) && supportsLanguage(model, language))
  const native = supported.filter((model) => model.kind === 'offline_nemo_transducer')
  const whisper = WHISPER_OPTIONS.flatMap(({ id, description }) => {
    const model = supported.find((entry) => entry.id === id && entry.kind === 'whisper_ggml')
    return model ? [{ model, description: native.length > 0 && id === 'whisper-base' ? 'Multilingual' : description }] : []
  })
  return [
    ...native.map((model, index) => ({ model, description: index === 0 ? 'Recommended' : 'Local transcription' })),
    ...whisper,
  ]
}

export function voiceSetupPlan(
  detection: SetupLanguageResponse,
  models: readonly ModelInfo[],
  liveModel: string,
  locales: readonly string[],
  /** The read-aloud backend configured now (`voice::doctor`'s `tts.backend`). */
  readAloudBackend?: string,
): VoiceSetupPlan {
  const language = detection.language.toLowerCase()
  const transcription = voiceSetupTranscriptionOptions(models, language)[0]?.model
  const liveModels = models.filter((m) => m.kind === 'streaming_transducer')
  const live = liveModels.find((m) => m.id === liveModel) ?? liveModels.find((m) => m.id === DEFAULTS.model)
  if (!transcription || !live) throw new Error('The setup models are missing from the Voice catalog.')

  const preferredLocale = locales.find((locale) => locale.toLowerCase().split('-')[0] === language)
  const region = new Intl.Locale(preferredLocale ?? language).maximize().region
  const regionalCode = `${language}-${region?.toLowerCase() ?? ''}`
  const voices = models.filter((m) => m.kind === 'piper_onnx' &&
    m.languages.some((code) => code.toLowerCase().split('-')[0] === language))
  const matchesRegion = (m: ModelInfo) => m.languages.some((code) => code.toLowerCase() === regionalCode)
  voices.sort((a, b) => Number(matchesRegion(b)) - Number(matchesRegion(a)) ||
    Number(b.installed) - Number(a.installed) || a.size_bytes - b.size_bytes || a.id.localeCompare(b.id))

  const keepsReadAloud = !setupReplacesReadAloud(readAloudBackend)
  return {
    language,
    transcription,
    live,
    piper: detection.piper_available && !keepsReadAloud ? voices[0] : undefined,
    piperAvailable: detection.piper_available,
    ...(keepsReadAloud ? { keepsReadAloud } : {}),
  }
}

export function voiceSetupConfig(current: JsonObject, plan: VoiceSetupPlan): JsonObject {
  let next = useModelConfig(useModelConfig(current, plan.live), plan.transcription)
  if (plan.transcription.kind === 'whisper_ggml') {
    next = setPath(next, ['stt', 'whisper_cpp', 'language'], 'auto')
    next = setPath(next, ['stt', 'whisper_cpp', 'command'], '')
  }
  const tts = (current.tts ?? {}) as JsonObject
  const piper = plan.piper && setupReplacesReadAloud(tts.backend) ? plan.piper : undefined
  return { ...(piper ? useModelConfig(next, piper) : next), setup_completed: true }
}
