/**
 * Who listens and who reads aloud, as `voice::choices::list` answers it. The
 * page draws its sentences as they come and makes a choice through
 * `voice::choices::set` alone, so the settings of a choice are written in one
 * place, the worker.
 *
 * A key goes from this browser to the secrets worker and llm-router's
 * settings get its reference; the voice worker never sees it.
 */

import type { ExtensionIii, Host, JsonValue } from '@iii-dev/console-ui'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { patchConfig, setPath } from './config'
import { problemOf } from './format'
import { readingRoute } from './reading-route'
import type { DoctorResponse } from './types'

export type Side = 'listening' | 'reading'

export type Need =
  | { kind: 'worker'; worker: string; name: string; brings: string[]; installed?: true; stopped?: true; says: string }
  | { kind: 'key'; provider: string; key_name?: string; url?: string; allow?: string[]; says: string }
  | { kind: 'address'; says: string }
  | { kind: 'download'; size_bytes: number; parts: { id: string; name: string; size_bytes: number }[]; says: string }
  | { kind: 'program'; program: string; says: string }

export interface Choice {
  /** Opaque: only ever sent back. */
  id: string
  kind: 'service' | 'engine' | 'off'
  name: string
  about: string
  ready: boolean
  needs: Need[]
  goes_to?: { place: string; name: string; says: string }
  by?: { worker: string; author: string; verified: boolean }
  address?: string
  key_ref?: string
  /** A key is kept for this address, one the worker does not show when there is no `key_ref`. */
  key_kept?: true
  types_model?: true
  disk_bytes?: number
  memory_bytes?: number
  memory_note?: string
  faster?: { size_bytes: number; says: string }
  live_from?: string[]
  model?: string
  models?: { id: string; name: string; trait?: 'better' | 'faster' }[]
  voice?: { id: string; name: string }
  voices?: 'list' | 'type'
}

export interface LiveSource {
  id: string
  name: string
  says: string
  ready: boolean
  download_bytes?: number
  charges?: string
}

export interface SideChoices {
  chosen: string | null
  ready: boolean
  options: Choice[]
  getting?: { option: string; received_bytes: number; total_bytes: number }
  live_words?: { on: boolean; from?: string; sources: LiveSource[] }
  /** What becomes of the text after it was heard; absent on a worker that does not say. */
  cleanup?: { on: boolean; model?: string; says: string }
}

export interface Choices {
  listening: SideChoices
  reading: SideChoices
  memory: { unload_after_minutes: number; loaded: { id: string; name: string }[] }
}

export type SetChoice = {
  for: Side
  option: string
  model?: string
  voice?: string
  live_words?: boolean
  live_words_from?: string
  address?: string
  key_ref?: string
  download?: true
}

export interface CheckReport {
  supported: boolean
  checks: { id: string; name: string; state: 'yes' | 'no' | 'unknown'; says: string; how?: string; proof?: string }[]
  sample?: Sound
  models?: Record<Side, { id: string; name: string }[]>
  credits?: { left: number; limit: number }
  manage_url?: string
}

export interface Sound {
  audio_base64: string
  mime: string
}

export interface VoiceEntry {
  id: string
  name: string
  languages?: string[]
  gender?: string
  about?: string
  own?: boolean
  chosen?: boolean
  installed?: boolean
  size_bytes?: number
  sample?: { url?: string; spends?: boolean; says?: string }
}

export interface VoicesPage {
  voices: VoiceEntry[]
  next_cursor?: string
  /** The service has more than it lists: a search finds them. */
  more?: boolean
}

export type ChoiceEvent = {
  for?: Side
  option?: string
  state: 'getting' | 'chosen' | 'failed' | 'cancelled' | 'options'
  received_bytes?: number
  total_bytes?: number
  problem?: { message: string }
}

const LIST_TIMEOUT_MS = 15_000
const CHECK_TIMEOUT_MS = 30_000

export const choicesList = (iii: ExtensionIii) =>
  iii.call<Choices>('voice::choices::list', {}, { timeoutMs: LIST_TIMEOUT_MS })
export const choicesSet = (iii: ExtensionIii, choice: SetChoice) =>
  iii.call<{ applied: boolean }>('voice::choices::set', choice, { timeoutMs: CHECK_TIMEOUT_MS })
export const choicesCancel = (iii: ExtensionIii, side: Side) =>
  iii.call<{ cancelled: boolean }>('voice::choices::cancel', { for: side })
export const choicesCheck = (
  iii: ExtensionIii,
  request: { for: Side; option: string; spend?: true; address?: string; key_ref?: string },
) => iii.call<CheckReport>('voice::choices::check', request, { timeoutMs: CHECK_TIMEOUT_MS })
export const voicesList = (
  iii: ExtensionIii,
  request: { option: string; model?: string; search?: string; cursor?: string; limit?: number },
) => iii.call<VoicesPage>('voice::voices::list', request, { timeoutMs: CHECK_TIMEOUT_MS })
export const voicesSample = (
  iii: ExtensionIii,
  request: { option: string; voice: string; model?: string; address?: string; key_ref?: string },
) => iii.call<Sound>('voice::voices::sample', request, { timeoutMs: 60_000 })

/** A refusal in its own words: the code before them is for programs. */
export const problemMessage = (err: unknown) => problemOf(err).message

/** The options a side shows, live: another tab, an app or a provider that came or went changes them. */
export function useChoices(host: Host) {
  const [choices, setChoices] = useState<Choices | null>(null)
  const [listError, setListError] = useState<string | null>(null)
  // Apart from the list's own error: a reload in the background must not hide why a choice failed.
  const [failure, setFailure] = useState<string | null>(null)
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  const latest = useRef(0)
  /** `background`: nobody asked for it, so what failed stays on the screen. */
  const refresh = useCallback(async (background = false) => {
    const request = ++latest.current
    if (!background) setFailure(null)
    try {
      const next = await choicesList(host.iii)
      if (request !== latest.current) return
      setChoices(next)
      setListError(null)
    } catch (err) {
      if (request === latest.current) setListError(problemMessage(err))
    }
  }, [host.iii])

  useEffect(() => {
    void refresh()
    const localFn = `iii::voice-ui::choice::${instance}`
    const offHandler = host.iii.on<ChoiceEvent>(localFn, (event) => {
      if (event.state === 'getting') {
        setChoices((current) => current && withProgress(current, event))
        return
      }
      if (event.state === 'failed' && event.problem) setFailure(event.problem.message)
      void refresh(event.state === 'failed' || event.state === 'options')
    })
    let offObserver: (() => void) | null = null
    try {
      offObserver = host.iii.observe('voice::on-choice', `${localFn}::${host.iii.browserId}`)
    } catch {
      offObserver = null
    }
    return () => {
      offObserver?.()
      offHandler()
    }
  }, [host.iii, instance, refresh])

  return { choices, error: failure ?? listError, refresh }
}

export function withProgress(choices: Choices, event: ChoiceEvent): Choices {
  const { for: side, option, received_bytes = 0, total_bytes = 0 } = event
  if (!side || !option) return choices
  return { ...choices, [side]: { ...choices[side], getting: { option, received_bytes, total_bytes } } }
}

export const optionOf = (side: SideChoices | undefined, id: string | null | undefined): Choice | undefined =>
  side?.options.find((option) => option.id === id)

/** Who listens and who reads aloud, by the names of the choices, after what the speech settings put before them. */
export function whoSpeaks(choices: Choices | null, report: Pick<DoctorResponse, 'stt' | 'tts'> | null): string {
  if (!choices) return 'Speech to text and text to speech'
  const { listening, reading } = choices
  const listens = optionOf(listening, listening.chosen)
  const reads = optionOf(reading, reading.chosen)
  const presets = report !== null && report.tts.backend !== 'off' && readingRoute(report.tts).presetLanguages > 0
  if (!listens && !reads && !presets) return 'Not set up yet'
  const stt = report?.stt
  // The model of a language stands in for the one of the choice.
  const instead = stt?.backend === 'router' && stt.dictation_model !== stt.model ? stt.dictation_model : undefined
  const reader = reads ? (reads.kind === 'off' ? 'reading aloud off' : `${reads.name} reads aloud`) : 'nobody reads aloud yet'
  return [
    listens ? (listens.kind === 'off' ? 'Listening off' : `${instead ?? listens.name} listens`) : 'Nobody listens yet',
    presets ? `language presets read first, else ${reader}` : reader,
  ].join(' · ')
}

/** Who may show words while they are said with this option. */
export const liveSourcesOf = (side: SideChoices, option: Choice): LiveSource[] =>
  (option.live_from ?? []).flatMap((id) => side.live_words?.sources.find((source) => source.id === id) ?? [])

export interface Draft {
  model?: string
  voice?: string
  /** The source of the live words; empty when they are off. */
  live: string
  address?: string
  /** Only when the person changed it, '' for none: a kept key may be one this page cannot see. */
  keyRef?: string
}

/** What the fields show when an option is opened: what it has now. */
export function draftOf(side: SideChoices, option: Choice): Draft {
  return {
    model: option.model,
    voice: option.voice?.id,
    // A service writes when the sentence ends unless the person asks for more.
    live: option.id === side.chosen
      ? (side.live_words?.on && side.live_words.from) || ''
      : option.kind === 'engine' ? (liveSourcesOf(side, option).find((source) => !source.charges)?.id ?? '') : '',
    address: option.address,
  }
}

/** The key that goes with the address typed: the kept one is for the address it was kept with. */
export function keyOf(option: Choice, draft: Draft): { ref?: string; kept: boolean; left: boolean } {
  if (draft.keyRef !== undefined) return { ref: draft.keyRef || undefined, kept: false, left: false }
  const kept = Boolean(option.key_kept || option.key_ref)
  const at = (address = '') => address.trim().replace(/\/+$/, '')
  const moved = at(draft.address) !== at(option.address)
  return moved ? { kept: false, left: kept } : { ref: option.key_ref, kept: kept && !option.key_ref, left: false }
}

/** What a request about a typed address carries. */
export const typed = (draft: Draft) => ({
  address: draft.address?.trim() ?? '',
  ...(draft.keyRef === undefined ? {} : { key_ref: draft.keyRef }),
})

/** A size as the worker writes it in its own sentences. */
export const megabytes = (bytes: number) =>
  bytes < 1_000_000_000 ? `${Math.ceil(bytes / 1_000_000)} MB` : `${(bytes / 1_000_000_000).toFixed(1)} GB`

/** What an option takes, in a word or two, before it is opened. */
export function takes(option: Choice): string | null {
  const need = option.needs[0]
  switch (need?.kind) {
    case 'worker':
      return need.installed ? 'Starting' : need.stopped ? 'Stopped' : 'Not installed'
    case 'key':
      return 'Needs a key'
    case 'download':
      return megabytes(need.size_bytes)
    case 'program':
      return `Needs ${need.program}`
    default:
      return null
  }
}

/** The bytes a yes stands for: the option's own, and those of its live words. */
export function downloadSize(option: Choice, live: LiveSource | undefined): number {
  const need = option.needs.find((entry) => entry.kind === 'download')
  const liveBytes = live && !live.ready && live.id !== option.id ? (live.download_bytes ?? 0) : 0
  return (need?.kind === 'download' ? need.size_bytes : 0) + liveBytes
}

export function setRequest(side: Side, option: Choice, draft: Draft, live: LiveSource | undefined, size: number): SetChoice {
  return {
    for: side,
    option: option.id,
    ...(draft.model ? { model: draft.model } : {}),
    ...(side === 'reading' && draft.voice !== undefined ? { voice: draft.voice } : {}),
    ...(side === 'listening' ? { live_words: Boolean(live) } : {}),
    ...(live ? { live_words_from: live.id } : {}),
    ...(option.types_model ? typed(draft) : {}),
    ...(size > 0 ? { download: true as const } : {}),
  }
}

/** Whether the fields say something else than what works now. */
export function isChanged(side: SideChoices, option: Choice, draft: Draft): boolean {
  if (side.chosen !== option.id) return true
  if (draft.keyRef !== undefined && (draft.keyRef !== (option.key_ref ?? '') || option.key_kept)) return true
  const now = draftOf(side, option)
  return (Object.keys(now) as (keyof Draft)[]).some((key) => (now[key] ?? '') !== (draft[key] ?? ''))
}

/** Points llm-router at a key the secrets worker keeps. */
export async function keepKey(iii: ExtensionIii, provider: string, reference: JsonValue | undefined) {
  const { configurations } = await iii.call<{ configurations: { id: string; metadata?: { ui_form?: string } | null }[] }>(
    'configuration::list',
    {},
  )
  const router = configurations.find((entry) => entry.id === 'llm-router' || entry.metadata?.ui_form === 'llm-router')
  if (!router) throw new Error('LLM Router has no settings on this engine yet. Try again in a moment.')
  await patchConfig(iii, (current) => setPath(current, ['providers', provider, 'api_key'], reference), router.id)
}

/** What this page put on the engine, so that taking the service out knows what is Voice's to remove. */
export const noteAdded = (iii: ExtensionIii, added: { worker?: string; key_name?: string }) =>
  iii.call('voice::choices::set', { added })

export const secretExists = (iii: ExtensionIii, name: string): Promise<boolean> =>
  iii.call('secrets::get', { name }).then(
    () => true,
    () => false,
  )

const languageNames = new Intl.DisplayNames(['en'], { type: 'language' })
function languageName(code: string): string {
  try {
    return languageNames.of(code) ?? code
  } catch {
    // A service may answer something that is not a language tag.
    return code
  }
}

function voiceDescription(voice: VoiceEntry): string {
  return [voice.about, voice.gender, voice.languages?.map(languageName).join(', ')].filter(Boolean).join(' · ')
}

/** The person's own voices, then the service's. */
export function voiceGroups(voices: readonly VoiceEntry[], service: string) {
  const option = (voice: VoiceEntry) => ({
    value: voice.id,
    label: voice.name,
    description: voiceDescription(voice) || undefined,
  })
  return [
    { label: 'Your voices', options: voices.filter((voice) => voice.own).map(option) },
    { label: `${service} voices`, options: voices.filter((voice) => !voice.own).map(option) },
  ].filter((group) => group.options.length > 0)
}

const OPERATION_POLL_MS = 1000

/** Adds one worker with compose and follows it to its end; throws with compose's own reason. */
export async function addWorker(iii: ExtensionIii, worker: string, alive: () => boolean): Promise<void> {
  const requested = `voice-ui-${crypto.randomUUID()}`
  const accepted = await iii.call<{ operation_id?: string; status?: string; error?: { message?: string } }>(
    'compose::add',
    { workers: [worker], operation_id: requested },
    { timeoutMs: 600_000 },
  )
  if (accepted?.status === 'failed') throw new Error(accepted.error?.message ?? `${worker} could not be added.`)
  const operation_id = accepted?.operation_id ?? requested
  while (alive()) {
    const now = await iii.call<{ status?: string; last_event?: { detail?: string } | null }>('compose::operation', { operation_id })
    if (now?.status === 'failed' || now?.status === 'cancelled') {
      throw new Error(now.last_event?.detail || `${worker} could not be added.`)
    }
    if (now?.status !== 'running') break
    await new Promise((resolve) => window.setTimeout(resolve, OPERATION_POLL_MS))
  }
  await noteAdded(iii, { worker })
}
