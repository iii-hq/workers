import { useSyncExternalStore } from 'react'
import { listSkills, type SkillEntry } from '@/lib/backend/directory-prompts'
import { getIiiClient } from '@/lib/iii-client'
import { indexPhrases, type PhraseIndex } from '@/lib/skill-phrases'

/**
 * The phrases of all skills, for every composer of the page, and whether the
 * person wants them found at all. Per browser, like the send key.
 */
export interface SkillPhrases {
  /** Null: there is nothing to look for. */
  index: PhraseIndex | null
  /** All that are listed, also without a phrase. */
  skills: ReadonlyMap<string, SkillEntry>
}

const NONE: SkillPhrases = { index: null, skills: new Map() }
/** A list this old is read again when a composer is used. */
const FRESH_MS = 30_000
const OFF_KEY = 'iii-skill-phrases-off'

let known = NONE
let shown = NONE
let readAt = Number.NEGATIVE_INFINITY
let reading: Promise<void> | null = null
const listeners = new Set<() => void>()

function show(next: SkillPhrases) {
  known = next
  const now = loadSkillPhrasesOn() ? known : NONE
  if (now === shown) return
  shown = now
  for (const listener of listeners) listener()
}

export function skillPhrases(): SkillPhrases {
  return shown
}

export function onSkillPhrases(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function useSkillPhrases(): SkillPhrases {
  return useSyncExternalStore(onSkillPhrases, skillPhrases, () => NONE)
}

function of(rows: readonly SkillEntry[]): SkillPhrases {
  if (rows.length === 0) return NONE
  const phrased = rows.filter((row) => row.phrases?.length)
  const index = indexPhrases(
    phrased.map((row) => ({
      id: row.id,
      phrases: row.phrases ?? [],
      // Wherever the skill lies: one in their own folder can be somebody else's.
      own: row.phrases_by === 'person',
    })),
  )
  return {
    index: phrased.length > 0 ? index : null,
    skills: new Map(rows.map((row) => [row.id, row])),
  }
}

/** `all` as if the skills that `isOff` names were not installed. */
export function withoutSkills(
  all: SkillPhrases,
  isOff: (skill: SkillEntry) => boolean,
): SkillPhrases {
  const rows = [...all.skills.values()]
  const on = rows.filter((row) => !isOff(row))
  return on.length === rows.length ? all : of(on)
}

function take(rows: readonly SkillEntry[]) {
  const before = JSON.stringify([...known.skills.values()])
  if (JSON.stringify(rows) !== before) show(of(rows))
}

/** Reads the list when it is missing or old. Without an answer what is known
 *  stays, and with an older directory worker there are no phrases. */
export function refreshSkillPhrases(): Promise<void> {
  if (reading) return reading
  if (!loadSkillPhrasesOn() || Date.now() - readAt < FRESH_MS) {
    return Promise.resolve()
  }
  reading = (async () => {
    try {
      take(await listSkills(await getIiiClient()))
      readAt = Date.now()
    } catch {
      // The next use of a composer asks again.
    } finally {
      reading = null
    }
  })()
  return reading
}

export function loadSkillPhrasesOn(): boolean {
  try {
    return localStorage.getItem(OFF_KEY) === null
  } catch {
    return true
  }
}

const onSwitch = new Set<() => void>()
export function useSkillPhrasesOn(): boolean {
  return useSyncExternalStore(
    (changed) => {
      onSwitch.add(changed)
      return () => {
        onSwitch.delete(changed)
      }
    },
    loadSkillPhrasesOn,
    () => true,
  )
}

export function saveSkillPhrasesOn(on: boolean): void {
  try {
    if (on) localStorage.removeItem(OFF_KEY)
    else localStorage.setItem(OFF_KEY, '1')
  } catch {
    // Private mode: the choice doesn't last.
  }
  switched()
}

function switched() {
  for (const listener of onSwitch) listener()
  show(known)
  void refreshSkillPhrases()
}

// Another tab's change arrives as a storage event.
if (typeof window !== 'undefined') {
  window.addEventListener('storage', (event) => {
    if (event.key === OFF_KEY) switched()
  })
}

export function resetSkillPhrasesForTests(): void {
  known = NONE
  shown = NONE
  readAt = Number.NEGATIVE_INFINITY
  reading = null
}

/** A list without an engine to ask. */
export function seedSkillPhrasesForTests(rows: readonly SkillEntry[]): void {
  resetSkillPhrasesForTests()
  readAt = Number.POSITIVE_INFINITY
  take(rows)
}
