/**
 * Thin typed wrappers over `host.iii.call` for every `voice::*`
 * function. Each wrapper takes the tab's `ExtensionIii` client directly
 * (not the whole `Host`), so callers stay decoupled from the console
 * runtime and every wrapper is trivially testable with a fake.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { readingRoute } from './reading-route'
import type {
  CustomModelEntry,
  DictationListResponse,
  DictationPushRequest,
  DictationPushResponse,
  DictationStartRequest,
  DictationStartResponse,
  DictationStopRequest,
  DictationStopResponse,
  DoctorResponse,
  ModelsDownloadRequest,
  ModelsDownloadResponse,
  ModelsListResponse,
  ModelsRemoveRequest,
  ModelsRemoveResponse,
  RouterModelsListResponse,
  SetupLanguageResponse,
  SpeakRequest,
  SpeakResponse,
  SpeakStopRequest,
  SpeakStopResponse,
  TranscribeRequest,
  TranscribeResponse,
} from './types'

const TRANSCRIBE_TIMEOUT_MS = 10 * 60 * 1000
/** Stop waits for the last sentence's second pass and the clean-up model. */
const DICTATION_STOP_TIMEOUT_MS = 60_000
const DOWNLOAD_TIMEOUT_MS = 60 * 60 * 1000

export function dictationStart(iii: ExtensionIii, req: DictationStartRequest): Promise<DictationStartResponse> {
  return iii.call<DictationStartResponse>('voice::dictation::start', req)
}

export function dictationPush(iii: ExtensionIii, req: DictationPushRequest): Promise<DictationPushResponse> {
  return iii.call<DictationPushResponse>('voice::dictation::push', req)
}

export function dictationStop(iii: ExtensionIii, req: DictationStopRequest): Promise<DictationStopResponse> {
  return iii.call<DictationStopResponse>('voice::dictation::stop', req, { timeoutMs: DICTATION_STOP_TIMEOUT_MS })
}

export function dictationList(iii: ExtensionIii): Promise<DictationListResponse> {
  return iii.call<DictationListResponse>('voice::dictation::list', {})
}

export function transcribe(iii: ExtensionIii, req: TranscribeRequest): Promise<TranscribeResponse> {
  return iii.call<TranscribeResponse>('voice::transcribe', req, { timeoutMs: TRANSCRIBE_TIMEOUT_MS })
}

export function speak(iii: ExtensionIii, req: SpeakRequest, attempts = 1): Promise<SpeakResponse> {
  // Each sequential attempt can use the full router timeout. Never silently
  // truncate a deadline beyond the range of a browser timer.
  const maxAttempts = Math.max(1, attempts)
  const timeoutMs = maxAttempts * 120_000 + 10_000
  if (!Number.isSafeInteger(maxAttempts) || timeoutMs > 2_147_483_647) {
    return Promise.reject(new Error('Too many speech attempts for browser playback.'))
  }
  return iii.call<SpeakResponse>('voice::speak', { ...req, max_attempts: maxAttempts }, { timeoutMs })
}

/** Use the displayed snapshot, including for queued chat fragments. The
 * worker rejects changed routes before synthesis. Never retry text silently. */
export function speakFromReport(
  iii: ExtensionIii,
  req: SpeakRequest,
  report: Pick<DoctorResponse, 'tts' | 'speech_version' | 'worker_instance' | 'tts_revision' | 'chat_router_provider'>,
  playback: 'manual' | 'queued' = 'manual',
): Promise<SpeakResponse> {
  const route = readingRoute(report.tts)
  const localOnly = route.engineIsLocal && route.presetLanguages === 0
  // Queued sentences can follow speed edits if the worker can still
  // enforce the original destination. Keep the version for older reports.
  const pinned = report.worker_instance && (localOnly || report.tts_revision !== undefined)
  return speak(iii, {
    ...req,
    local_only: localOnly,
    require_provider: playback === 'queued' || undefined,
    if_router_provider: playback === 'queued' ? report.chat_router_provider : undefined,
    if_speech_version: playback === 'queued' && pinned ? undefined : report.speech_version,
    if_instance: report.worker_instance,
    if_tts_revision: localOnly ? undefined : report.tts_revision,
  }, report.tts.presets?.max_attempts ?? 1)
}

export function speakStop(iii: ExtensionIii, req: SpeakStopRequest = {}): Promise<SpeakStopResponse> {
  return iii.call<SpeakStopResponse>('voice::speak::stop', req)
}

export function modelsList(iii: ExtensionIii): Promise<ModelsListResponse> {
  return iii.call<ModelsListResponse>('voice::models::list', {})
}

export function inspectCustomModel(iii: ExtensionIii, path: string): Promise<CustomModelEntry> {
  return iii.call<CustomModelEntry>('voice::models::inspect_custom', { path })
}

export function modelsDownload(iii: ExtensionIii, req: ModelsDownloadRequest = {}): Promise<ModelsDownloadResponse> {
  return iii.call<ModelsDownloadResponse>('voice::models::download', req, { timeoutMs: DOWNLOAD_TIMEOUT_MS })
}

/** `download`: the person's yes to the language detector's size, on the button that starts the recording. */
export function detectSetupLanguage(iii: ExtensionIii, pcm16Base64: string, download: boolean): Promise<SetupLanguageResponse> {
  return iii.call<SetupLanguageResponse>('voice::setup::detect_language', { pcm16_base64: pcm16Base64, download }, {
    timeoutMs: DOWNLOAD_TIMEOUT_MS,
  })
}

export function modelsRemove(iii: ExtensionIii, req: ModelsRemoveRequest): Promise<ModelsRemoveResponse> {
  return iii.call<ModelsRemoveResponse>('voice::models::remove', req)
}

export function doctor(iii: ExtensionIii): Promise<DoctorResponse> {
  return iii.call<DoctorResponse>('voice::doctor', {})
}

/** Speech models llm-router knows for one family; empty when no speech provider is registered. */
export function routerSpeechModels(iii: ExtensionIii, modality: 'stt' | 'tts'): Promise<RouterModelsListResponse> {
  return iii.call<RouterModelsListResponse>('router::models::list', { modality })
}
