import { errorCode } from '@iii-dev/console-ui/format'
import { useSyncExternalStore } from 'react'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { functionRegistered } from '@/lib/function-presence'
import { getIiiClient } from '@/lib/iii-client'
import { MOST_OPTIONS, meaningQuestion, skillMeant } from '@/lib/skill-meaning'
import { skillPhrases } from '@/lib/skill-phrase-source'

/**
 * Asks the judge which skill a sentence means, for every composer of the page,
 * and keeps the answers. Off until the person switches it on, since what they
 * write leaves the page before they send it. Per browser, like the send key.
 */

const TIME_MS = 3_000
const KEPT = 200
const KEY = 'iii-skill-meaning'
const CHANGE_EVENT = 'iii:skill-meaning'
const EVALUATE = 'judge::evaluate'

/** A chat's choice of no judge at all (`judge_provider`). */
export const JUDGE_OFF = 'off'

/** By judge and sentence. Null: no skill, or no answer, which isn't asked for
 *  again. */
const answers = new Map<string, string | null>()
/** The skills they were chosen from. */
let chosenFrom: ReadonlyMap<string, SkillEntry> | null = null
/** By judge: the most options it takes in one question. */
const limits = new Map<string, number>()
let asking = false

const keyOf = (sentence: string, judge = '') => `${judge}\n${sentence}`

/** The skill `sentence` means, null for none, undefined when nobody asked. */
export function knownMeaning(
  sentence: string,
  judge?: string,
): string | null | undefined {
  const { skills } = skillPhrases()
  if (skills !== chosenFrom) {
    answers.clear()
    chosenFrom = skills
  }
  return answers.get(keyOf(sentence, judge))
}

const UNWANTED = Symbol('unwanted')

/** Asks, after which `knownMeaning` has the answer. Undefined: another
 *  sentence is being asked about, here or in another chat. `judge`: the one
 *  the chat picked, else the default one answers. `isWanted` is asked right
 *  before the sentence would leave the page. */
export function askMeaning(
  sentence: string,
  judge: string | undefined,
  isWanted: () => boolean,
): Promise<void> | undefined {
  if (asking) return undefined
  asking = true
  return (async () => {
    const { skills } = skillPhrases()
    let meant: string | null = null
    let timer: ReturnType<typeof setTimeout> | undefined
    try {
      const late = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject({ code: 'deadline' }), TIME_MS)
      })
      const answer = ask(sentence, skills, judge, isWanted)
      meant = await Promise.race([answer, late])
    } catch (error) {
      if (error === UNWANTED) return
      // The code alone: a message can quote the sentence.
      console.warn(`[skill-meaning] no answer: ${errorCode(error) ?? 'failed'}`)
    } finally {
      clearTimeout(timer)
      asking = false
    }
    // An answer about another list of skills is none.
    knownMeaning(sentence, judge)
    if (skills !== chosenFrom) return
    answers.set(keyOf(sentence, judge), meant)
    for (const oldest of answers.keys()) {
      if (answers.size <= KEPT) break
      answers.delete(oldest)
    }
  })()
}

async function ask(
  sentence: string,
  skills: ReadonlyMap<string, SkillEntry>,
  judge: string | undefined,
  isWanted: () => boolean,
): Promise<string | null> {
  const until = Date.now() + TIME_MS
  const call = async (id: string, payload: object) => {
    const client = await getIiiClient()
    const left = until - Date.now()
    // Given up on meanwhile: nothing more leaves the page.
    if (left <= 0) throw { code: 'deadline' }
    if (!isWanted()) throw UNWANTED
    const answer = await client.call<{ status?: string; models?: unknown }>(
      id,
      { ...payload, timeout_ms: left, ...(judge ? { provider: judge } : {}) },
      { timeoutMs: left },
    )
    if (answer?.status !== 'ok') throw answer
    return answer
  }
  // The engine logs an error for each call of a function nobody has.
  if (!(await functionRegistered(EVALUATE))) {
    throw { code: 'function_not_found' }
  }
  const rows = [...skills.values()]
  let most = limits.get(judge ?? '')
  if (most === undefined) {
    const { models } = await call('judge::models::list', {})
    const cards = Array.isArray(models) ? models : []
    most = Math.min(
      MOST_OPTIONS,
      ...cards.flatMap(({ max_options }) => max_options ?? []),
    )
    // Without a card its model isn't loaded yet, and says nothing.
    if (cards.length > 0) limits.set(judge ?? '', most)
  }
  const question = meaningQuestion(sentence, rows, most)
  if (!question) return null
  try {
    return skillMeant(await call(EVALUATE, question))
  } catch (error) {
    // The default judge can be another one by now, with another limit.
    limits.delete(judge ?? '')
    throw error
  }
}

export function loadSkillMeaningOn(): boolean {
  try {
    return localStorage.getItem(KEY) === 'on'
  } catch {
    return false
  }
}

export function saveSkillMeaningOn(on: boolean): void {
  try {
    if (on) localStorage.setItem(KEY, 'on')
    else localStorage.removeItem(KEY)
  } catch {
    // Private mode: it stays off.
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useSkillMeaningOn(): boolean {
  return useSyncExternalStore(subscribe, loadSkillMeaningOn, () => false)
}

export function resetSkillMeaningForTests(): void {
  answers.clear()
  limits.clear()
  chosenFrom = null
  asking = false
}
