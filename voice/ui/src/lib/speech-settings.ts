/**
 * The speech settings record as the Voices section reads and edits it:
 * typed wrappers over `voice::settings::*`, `voice::presets::*` and the
 * router's voice and model lists, plus pure edits of the record so the
 * section's controls stay thin and every rule is tested here.
 */

import type { ExtensionIii, JsonValue } from '@iii-dev/console-ui'
import type { Option } from '../ui/option-select'

export type Place = 'engine' | 'device'
export type Fallback = 'chain' | 'fail'
export type TagPlacement = 'clause' | 'sentence'

export interface ChainEntry {
  model: string
  voice?: string
  settings?: { [key: string]: JsonValue }
  where?: Place
}

export interface Preset {
  label?: string
  chain: ChainEntry[]
  fallback?: Fallback
  tags?: { tag: string; placement: TagPlacement }
}

export interface LanguageSettings {
  speak?: string
  transcribe?: { live?: string; final: string; cleanup?: string }
}

export interface SpeechSettings {
  /** Returned on request, sent separately from the record on writes. */
  worker_instance?: string
  version: number
  speed: number
  default_language?: string
  languages: Record<string, LanguageSettings>
  presets: Record<string, Preset>
  cleanup: Record<string, JsonValue>
  modes: JsonValue[]
}

/** One voice as `router::voices::list` describes it. */
export interface RouterVoice {
  provider: string
  /** Absent when the voice is not tied to one model of its provider. */
  model?: string
  id: string
  name: string
  languages?: string[]
  gender?: string
  description?: string
}

export const SPEED_MIN = 0.25
export const SPEED_MAX = 4

export function speechSettings(iii: ExtensionIii): Promise<SpeechSettings> {
  return iii.call<SpeechSettings>('voice::settings::get', { refresh: true, with_instance: true })
}

export function saveSpeechSettings(iii: ExtensionIii, settings: SpeechSettings): Promise<{ version: number }> {
  const { worker_instance, ...record } = settings
  return iii.call<{ version: number }>('voice::settings::set', {
    settings: record, if_version: settings.version, if_instance: worker_instance,
  })
}

export function savePreset(
  iii: ExtensionIii,
  id: string,
  preset: Preset,
  ifVersion: number,
  instance?: string,
): Promise<{ version: number }> {
  return iii.call<{ version: number }>('voice::presets::set', { id, preset, if_version: ifVersion, if_instance: instance })
}

export function removePreset(
  iii: ExtensionIii,
  id: string,
  ifVersion: number,
  instance?: string,
): Promise<{ removed: boolean; version: number }> {
  return iii.call<{ removed: boolean; version: number }>('voice::presets::remove', { id, if_version: ifVersion, if_instance: instance })
}

export interface VoiceList {
  voices: RouterVoice[]
  notice?: string
}

export async function routerVoices(iii: ExtensionIii): Promise<VoiceList> {
  try {
    const reply = await iii.call<RouterVoice[] | { voices: RouterVoice[]; errors?: unknown[]; more?: string[] }>(
      'router::voices::list', {},
    )
    if (Array.isArray(reply)) return { voices: reply }
    if (!Array.isArray(reply?.voices)) throw new Error('Invalid voice list')
    if (reply.errors?.length || reply.more?.length) {
      return { voices: reply.voices, notice: 'Some voices are missing. You can type any voice ID.' }
    }
    return { voices: reply.voices }
  } catch (error) {
    const missing = (error as { code?: string } | null)?.code === 'function_not_found'
      || (error instanceof Error && /\bfunction_not_found\b/.test(error.message))
    return { voices: [], notice: missing
      ? 'This router has no voice list. Type a voice ID.'
      : 'Could not load voices. Press Refresh to retry or type a voice ID.' }
  }
}

/** The router form of a voice's model, as chain entries name it. */
export function voiceModel(voice: Pick<RouterVoice, 'provider' | 'model'>): string | null {
  if (!voice.model) return null
  return `${voice.provider}::${voice.model}`
}

/**
 * Whether `voice` belongs to `model`: the same `provider::model`, or the same
 * bare model id; a voice tied to no model belongs to every model of its
 * provider named with it.
 */
export function voiceMatches(voice: RouterVoice, model: string): boolean {
  const trimmed = model.trim()
  if (!voice.model) return providerOf(trimmed) !== '' && providerOf(trimmed) === voice.provider
  return trimmed.includes('::') ? voiceModel(voice) === trimmed : voice.model === trimmed
}

/** The voices of one chain entry's model, its current voice kept, the provider's default first. */
export function voiceOptions(voices: readonly RouterVoice[], model: string, current: string): Option[] {
  const seen = new Set<string>()
  const options: Option[] = voices
    .filter((v) => voiceMatches(v, model) && !seen.has(v.id) && Boolean(seen.add(v.id)))
    .map((v) => ({
      value: v.id,
      label: v.name || v.id,
      description:
        [v.gender, v.languages?.slice(0, 3).join(', '), v.description].filter(Boolean).join(' · ') || undefined,
    }))
  if (current && !options.some((o) => o.value === current)) options.push({ value: current, label: current })
  options.unshift({ value: '', label: 'Provider default', description: 'The voice the provider picks' })
  return options
}

/** A new preset id from its name: lower-case words joined by `-`, unique among `taken`. */
export function presetIdFrom(label: string, taken: readonly string[]): string {
  const base =
    label
      .normalize('NFKD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 56) || 'preset'
  let id = base
  for (let n = 2; taken.includes(id); n += 1) id = `${base}-${n}`
  return id
}

export function presetName(id: string, preset: Preset): string {
  return preset.label?.trim() || id
}

/** `model · voice → model · voice`, device-only entries marked. */
export function chainSummary(preset: Preset): string {
  return preset.chain
    .map((e) => `${e.model}${e.voice ? ` · ${e.voice}` : ''}${e.where === 'device' ? ' (device)' : ''}`)
    .join(' → ')
}

export function languagesUsing(settings: SpeechSettings, presetId: string): string[] {
  return Object.entries(settings.languages)
    .filter(([, language]) => language.speak === presetId)
    .map(([tag]) => tag)
}

// RFC 5646 §2.1. Keep the editor in step with the worker's language-tags
// parser. These grandfathered tags fall outside the regular grammar.
const irregular = /^(?:en-gb-oed|i-(?:ami|bnn|default|enochian|hak|klingon|lux|mingo|navajo|pwn|tao|tay|tsu)|sgn-(?:be-fr|be-nl|ch-de))$/
const language = '(?:[a-z]{2,3}(?:-[a-z]{3}){0,3}|[a-z]{4,8})'
const scriptRegion = '(?:-[a-z]{4})?(?:-(?:[a-z]{2}|[0-9]{3}))?'
const variants = '((?:-(?:[a-z0-9]{5,8}|[0-9][a-z0-9]{3}))*)'
const extensions = '((?:-[0-9a-wy-z](?:-[a-z0-9]{2,8})+)*)'
const privateUse = 'x(?:-[a-z0-9]{1,8})+'
const languageTag = new RegExp(`^${language}${scriptRegion}${variants}${extensions}(?:-${privateUse})?$`)
const privateTag = new RegExp(`^${privateUse}$`)

export function isLanguageTag(tag: string): boolean {
  if (tag.length > 35 || /[^a-zA-Z0-9-]/.test(tag)) return false
  const lower = tag.toLowerCase()
  if (irregular.test(lower) || privateTag.test(lower)) return true
  const match = languageTag.exec(lower)
  if (!match) return false
  const unique = (parts: string[]) => new Set(parts).size === parts.length
  return unique(match[1].split('-')) && unique(match[2].split('-').filter((part) => part.length === 1))
}

export function languageName(tag: string): string {
  try {
    return new Intl.DisplayNames(['en'], { type: 'language' }).of(tag) ?? tag
  } catch {
    return tag
  }
}

/** The record with `tag` read by `presetId`; `''` leaves the language without a preset. */
export function withLanguagePreset(settings: SpeechSettings, tag: string, presetId: string): SpeechSettings {
  const current = { ...(settings.languages[tag] ?? {}) }
  if (presetId) current.speak = presetId
  else delete current.speak
  return { ...settings, languages: { ...settings.languages, [tag]: current } }
}

export function withLanguage(settings: SpeechSettings, tag: string): SpeechSettings {
  if (existingLanguage(settings, tag)) return settings
  return { ...settings, languages: { ...settings.languages, [tag]: {} } }
}

/** The record without `tag`; the default language goes with it. */
export function withoutLanguage(settings: SpeechSettings, tag: string): SpeechSettings {
  const languages = { ...settings.languages }
  delete languages[tag]
  const next: SpeechSettings = { ...settings, languages }
  if (next.default_language === tag) delete next.default_language
  return next
}

export function withDefaultLanguage(settings: SpeechSettings, tag: string): SpeechSettings {
  const next: SpeechSettings = { ...settings }
  if (tag) next.default_language = tag
  else delete next.default_language
  return next
}

/** A speed the worker accepts, or `null`. */
export function parseSpeed(raw: string): number | null {
  const value = Number(raw)
  return Number.isFinite(value) && value >= SPEED_MIN && value <= SPEED_MAX ? value : null
}

/** Move one item up (`-1`) or down (`1`); out of range leaves the list as it is. */
export function moveItem<T>(items: readonly T[], index: number, delta: -1 | 1): T[] {
  const target = index + delta
  if (target < 0 || target >= items.length) return [...items]
  const next = [...items]
  ;[next[index], next[target]] = [next[target], next[index]]
  return next
}

/** The provider part of a router model id (`elevenlabs` of `elevenlabs::eleven_v3`), or `''`. */
export function providerOf(model: string): string {
  const at = model.indexOf('::')
  return at > 0 ? model.slice(0, at).trim() : ''
}

/** The configured language key equal to `tag` ignoring case, if any. */
export function existingLanguage(settings: SpeechSettings, tag: string): string | undefined {
  const wanted = tag.trim().toLowerCase()
  return Object.keys(settings.languages).find((key) => key.toLowerCase() === wanted)
}

/** A preset as it is saved: trimmed text, empty optional fields left out. */
export function cleanPreset(preset: Preset): Preset {
  const chain = preset.chain.map((entry) => {
    const next: ChainEntry = { model: entry.model.trim() }
    if (entry.voice?.trim()) next.voice = entry.voice.trim()
    if (entry.settings && Object.keys(entry.settings).length > 0) next.settings = entry.settings
    if (entry.where) next.where = entry.where
    return next
  })
  const next: Preset = { chain, fallback: preset.fallback ?? 'chain' }
  if (preset.label?.trim()) next.label = preset.label.trim()
  if (preset.tags?.tag.trim()) next.tags = { tag: preset.tags.tag.trim(), placement: preset.tags.placement }
  return next
}

/** Why the draft cannot be saved yet, or `null`. */
export function presetProblem(id: string, preset: Preset): string | null {
  if (!/^[A-Za-z0-9._-]{1,64}$/.test(id)) return 'The id takes 1 to 64 letters, digits, -, _ or .'
  if (preset.chain.length === 0) return 'Add at least one voice.'
  if (preset.chain.some((entry) => !entry.model.trim())) return 'Every voice needs a model.'
  for (const entry of preset.chain) {
    if (entry.where === 'device' || !entry.settings || !Object.keys(entry.settings).length) continue
    const model = entry.model.trim()
    const at = model.indexOf('::')
    if (at < 1 || at !== providerOf(model).length || !model.slice(at + 2).trim()) {
      return 'Use provider::model for a voice with provider settings.'
    }
  }
  if (preset.tags && !preset.tags.tag.trim()) return 'Type the tag, or choose No tag.'
  return null
}
