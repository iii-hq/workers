/**
 * Which way read-aloud text actually goes, from one `voice::doctor` report.
 * Once a language has a preset, the selected engine is only the fallback:
 * `voice::speak` calls that name no preset or voice (Read aloud here, the
 * chat turn summary) are read by the language's preset through llm-router,
 * and a preset that fails does not hand over to the engine. Off blocks both.
 */

import type { DoctorResponse } from './types'

type Tts = DoctorResponse['tts']

/** The read-aloud engine in a person's words. */
const ENGINE_NAMES: Record<string, string> = {
  piper: 'Piper voice',
  host: 'System voice',
  router: 'Provider voice',
  openai: 'OpenAI-compatible voice',
}

export function engineName(backend: string): string {
  return ENGINE_NAMES[backend] ?? backend
}

export type ReadingRoute = {
  /**
   * `ready`: no known gaps. `partial`: some routes are unavailable or
   * unverified. `blocked`: no route to try.
   * `off`: blocked by choice.
   */
  state: 'off' | 'ready' | 'partial' | 'blocked'
  /** A request can be sent: the engine is ready or an automatic preset can render. */
  canSpeak: boolean
  /** Languages whose preset reads instead of the engine; 0 when none or on an older worker. */
  presetLanguages: number
  presetsReady: boolean
  presetsUnverified: boolean
  deviceOnlyLanguages: number
  /** The engine runs on the worker, so only the preset path sends text to a provider. */
  engineIsLocal: boolean
}

export function readingRoute(tts: Tts): ReadingRoute {
  const presetLanguages = tts.presets?.languages ?? 0
  const presetsReady = presetLanguages > 0 && tts.presets?.available === true
  const engineIsLocal = tts.backend === 'host' || tts.backend === 'piper'
  const deviceOnlyLanguages = Math.max(0, presetLanguages - (tts.presets?.renderable_languages ?? presetLanguages))
  // The catalog can be empty even when a registered provider accepts
  // provider::model directly. Only the router can decide at request time.
  const presetsUnverified = tts.backend !== 'off' && !presetsReady && (tts.presets?.renderable_languages ?? 0) > 0
  const base = { presetLanguages, presetsReady, presetsUnverified, engineIsLocal, deviceOnlyLanguages }
  if (tts.backend === 'off') return { ...base, state: 'off', canSpeak: false, presetsReady: false }
  const canSpeak = tts.available || presetsReady || presetsUnverified
  const presetsFine = presetLanguages === 0 || (presetsReady && deviceOnlyLanguages === 0)
  const state = tts.available && presetsFine ? 'ready' : canSpeak ? 'partial' : 'blocked'
  return { ...base, state, canSpeak }
}

/** Where text goes, in a sentence or two; null when only the selected engine reads. */
export function routeSummary(route: ReadingRoute, tts: Tts, engine: string): string | null {
  if (route.state === 'off' || route.presetLanguages === 0) return null
  const leaves = route.engineIsLocal
    ? 'leaves the worker for a speech provider through llm-router'
    : 'goes through llm-router'
  const first = `When a language preset matches, text ${leaves}.`
  const coverage = route.deviceOnlyLanguages > 0
    ? ' Some presets are device-only. The worker cannot play them and does not switch to the default engine.'
    : ''
  if (!route.presetsReady) {
    const why = tts.presets?.problem ? ` (${tts.presets.problem})` : ''
    if (route.presetsUnverified) {
      return `${first} Preset playback is unverified${why}. A named provider may still work. ${engine} does not stand in for a failed preset.${coverage}`
    }
    return `${first} Preset playback is unavailable${why}. ${engine} does not stand in for a failed preset.`
  }
  if (!tts.available) return `${first}${coverage} ${engine} is not ready, so text without a matching preset cannot play.`
  return `${first}${coverage} ${engine} reads text when no preset matches.`
}

/** Why Speak is unavailable, or null when a request can go. */
export function blockedDetail(tts: Tts): string | null {
  if (tts.backend === 'off') return 'Choose a read-aloud engine in the voice configuration. Off blocks presets too.'
  if (readingRoute(tts).canSpeak) return null
  const engine = tts.problem ?? 'Install the selected speech engine on the worker and download its voice in Models.'
  const presets = tts.presets && tts.presets.languages > 0 ? ` Presets: ${tts.presets.problem ?? 'not available.'}` : ''
  return engine + presets
}
