/**
 * How this person likes to be read to. Kept in this browser, as the dictation
 * key is: the phone on a walk and the laptop at the desk each want their own.
 * The player does speed and volume, so they hold for every voice, and a change is
 * heard at once without making the sound again. The rest goes along with each
 * reading; who reads aloud at all is chosen for the engine, on Setup.
 */

import { useSyncExternalStore } from 'react'

export interface ReadingSettings {
  /** 1 is the voice's own pace. `null`: not chosen here, so a pace set for the engine counts. */
  speed: number | null
  /** 0 to 1. */
  volume: number
  /** Instead of the voice that is set for the engine, while the same service and model read there. */
  voice: { option: string; model: string | null; id: string; name: string } | null
  /** BCP-47; empty leaves it to the voice. */
  language: string
  /** Read new answers by themselves, in every chat that is opened. */
  auto: boolean
  /** What of an answer is read beside its sentences. */
  code: boolean
  tables: boolean
  links: boolean
}

export const READING_SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2] as const
export const DEFAULT_READING: Readonly<ReadingSettings> = {
  speed: null, volume: 1, voice: null, language: '', auto: false, code: false, tables: true, links: true,
}
export const READING_STORAGE = 'iii-voice-reading'

const within = (value: unknown, least: number, most: number, otherwise: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(most, Math.max(least, value)) : otherwise

function voiceOf(kept: unknown): ReadingSettings['voice'] {
  const voice = kept as Partial<Record<'option' | 'model' | 'id' | 'name', unknown>> | null | undefined
  if (typeof voice?.option !== 'string' || typeof voice.id !== 'string' || !voice.id) return null
  return { option: voice.option, model: typeof voice.model === 'string' ? voice.model : null, id: voice.id, name: typeof voice.name === 'string' ? voice.name : voice.id }
}

/** Whatever was kept, by this version or another: what can't be used is the default. */
export function parseReading(kept: string | null | undefined): ReadingSettings {
  let read: Partial<Record<keyof ReadingSettings, unknown>> = {}
  try {
    const value: unknown = JSON.parse(kept ?? '{}')
    if (value && typeof value === 'object') read = value
  } catch {
    // Not ours: the defaults hold.
  }
  return {
    speed: typeof read.speed === 'number' ? within(read.speed, READING_SPEEDS[0], READING_SPEEDS[READING_SPEEDS.length - 1], 1) : null,
    volume: within(read.volume, 0, 1, DEFAULT_READING.volume),
    voice: voiceOf(read.voice),
    language: typeof read.language === 'string' && /^[a-zA-Z]{2,3}(-[a-zA-Z0-9]{2,8})*$/.test(read.language) ? read.language : '',
    auto: read.auto === true,
    code: read.code === true,
    tables: read.tables !== false,
    links: read.links !== false,
  }
}

/** What `voice::speech::prepare` takes of them. */
export type ReadParts = Pick<ReadingSettings, 'code' | 'tables' | 'links'>
export const readParts = ({ code, tables, links }: ReadingSettings): ReadParts => ({ code, tables, links })

/** Who reads aloud on the engine: an option of `voice::choices::list`, and its model. */
export interface Reads { option: string; model: string | null }

/** Whether the voice somebody chose can be had there: another service or model may not know it. */
export const isTheirs = (voice: NonNullable<ReadingSettings['voice']>, reads: Reads | null): boolean =>
  voice.option === reads?.option && voice.model === reads.model

/**
 * What `voice::speak` takes of them, where `reads` reads. The player does a chosen
 * speed, so the voice keeps to its own pace then: two would multiply.
 */
export const readBy = ({ voice, language, speed }: ReadingSettings, reads: Reads | null) => ({
  ...(voice && isTheirs(voice, reads) ? { voice: voice.id } : {}),
  ...(speed === null ? {} : { speed: 1 }),
  ...(language ? { language } : {}),
})

const listeners = new Set<() => void>()
let current: ReadingSettings | null = null

export function readingSettings(): ReadingSettings {
  if (current) return current
  try {
    current = parseReading(window.localStorage.getItem(READING_STORAGE))
  } catch {
    // Storage can be blocked: the choice holds until the page is closed.
    current = { ...DEFAULT_READING }
  }
  return current
}

export function changeReading(change: Partial<ReadingSettings>): void {
  current = { ...readingSettings(), ...change }
  try {
    // Only what differs, so a later default reaches who never chose.
    const chosen = Object.entries(current).filter(([key, value]) => value !== DEFAULT_READING[key as keyof ReadingSettings])
    if (chosen.length) window.localStorage.setItem(READING_STORAGE, JSON.stringify(Object.fromEntries(chosen)))
    else window.localStorage.removeItem(READING_STORAGE)
  } catch {
    // As above.
  }
  for (const listener of listeners) listener()
}

export function subscribeReading(listener: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key !== null && event.key !== READING_STORAGE) return
    current = null
    listener()
  }
  listeners.add(listener)
  window.addEventListener('storage', onStorage)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', onStorage)
  }
}

export function useReadingSettings(): ReadingSettings {
  return useSyncExternalStore(subscribeReading, readingSettings, () => DEFAULT_READING)
}
