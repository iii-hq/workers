/**
 * What a person does to a memory. Each says how it went, with a way back for
 * as long as the toast stays: the worker puts back the revision that was
 * there, and refuses when somebody changed it since.
 */

import { batch, iii, type JsonObject } from '@iii-dev/native-ui'
import { type Memory, readMemory, WEEK_TAG } from './model/api'
import { FN, load, place, put, readings, toast, why } from './store'
import { goes, told, type Who, whoOf } from './who'
import { dropOf } from './writing'

/** One record a change wrote, and the revision it had before: null when the change made it. */
export interface Written {
  bank: string
  id: string
  revision: number
  to: number | null
}

const wrote = (after: Memory, before: number | null = after.revision - 1): Written => ({
  bank: after.bank,
  id: after.id,
  revision: after.revision,
  to: before !== null && before >= 0 ? before : null,
})

/**
 * Calls a write; a failure is a toast that begins with `what`. `again`: what
 * asked for it is not on screen any more, so the toast offers it once more.
 */
async function act(what: string, fn: string, payload: JsonObject, again = false): Promise<JsonObject | null> {
  for (;;) {
    let said = 'The engine is not connected'
    let lasts = again
    if (iii.env.online) {
      try {
        const before = readings()
        const answer = await iii.call<JsonObject>(fn, payload)
        // All of it was read meanwhile, and what the answer says may be older than that: read again, once it is shown.
        if (readings() !== before) setTimeout(() => void load(), 0)
        return answer
      } catch (e) {
        const changed = /changed since/.test((e as Error).message ?? '')
        said = changed ? CHANGED : `Couldn’t ${what}: ${why(e)}`
        lasts &&= !changed
        // It may be gone, or changed by someone else: show what is there.
        void load()
      }
    }
    if (!lasts) {
      toast(said, 'error')
      return null
    }
    if (!(await iii.ui.toast(said, { kind: 'error', action: 'Try again' }))) return null
  }
}

const CHANGED = 'It changed meanwhile. This is what it says now.'

/** Why the worker wrote nothing, in the person's words. */
function refused(skipped: unknown): void {
  const said: Record<string, string> = {
    text_exists: 'It knows that already, in the same words.',
    no_change: 'Those are the words it has.',
    invalid_text: 'A memory is a sentence or two: this is too short for one, or too long.',
    flagged: 'It reads like an order to an agent, so it was not saved. Say it as a fact.',
    gone: 'The words from before are not on disk any more.',
  }
  toast(said[String(skipped)] ?? CHANGED, skipped === 'text_exists' || skipped === 'no_change' ? 'info' : 'error')
  void load()
}

/** What a screen says of a change, and what it does when it is taken back. */
export interface Saying {
  said?: string
  undone?: () => void
}

/**
 * Shows a memory with other words, or in another place, and takes along what has it, in one step: it is never gone.
 * Gives the way back.
 */
function become(who: Who, left: Memory, to: Memory, then?: (after: Memory) => void): Back {
  // An answer that comes late can be of what is no more: it went on from there.
  const isNow = (m: Memory) => told(m.key)?.revision === m.revision
  batch(() => {
    put(left, to)
    if (isNow(to)) goes(who, to)
    then?.(to)
  })
  return (were) => {
    const old = were.find((m) => m.key === left.key)
    if (old && isNow(old)) goes(who, old)
  }
}
/** What goes back with a change that is taken back, in the same step: the memories are as they were. */
type Back = (were: readonly Memory[]) => void

/** Says it is done and offers the way back. Gives the changes, for a screen that keeps them. */
function done(text: string, changes: Written[], undone?: () => void, back?: Back): Written[] {
  void iii.ui.toast(text, { kind: 'success', action: 'Undo' }).then(async (pressed) => {
    if (pressed && (await undo(changes, true, back))) undone?.()
  })
  return changes
}

/** Takes a change back; false when it was not. The same one asked for again finishes one that stopped half way. */
export async function undo(changes: readonly Written[], again = false, back?: Back): Promise<boolean> {
  const memories = changes.map(({ to, ...c }) => (to === null ? c : { ...c, to })) as unknown as JsonObject[]
  const answer = await act('undo', FN.restore, { memories }, again)
  if (!answer) return false
  if (answer.restored !== true) {
    refused(answer.skipped)
    return false
  }
  const all = Array.isArray(answer.memories) ? answer.memories : []
  const were = changes.map((c, i) => readMemory(all[i], c.bank)).filter((m): m is Memory => m !== null)
  batch(() => {
    put(...were)
    back?.(were)
  })
  return true
}

const at = (m: Memory): JsonObject => ({ bank: m.bank, id: m.id, expected_memory: { revision: m.revision } })

/** Writes a change of one memory in place, shows it, and gives it back. */
async function change(what: string, m: Memory, more: JsonObject): Promise<Memory | null> {
  const answer = await act(what, FN.update, { ...at(m), ...more })
  const after = answer && readMemory(answer.memory, m.bank)
  if (after) put(after)
  return after
}

/** The person says it is so: it counts as said again, from now. */
export async function right(m: Memory, say: Saying = {}): Promise<Written[] | null> {
  const after = await change('save that', m, { again: true })
  const said = m.note ? 'Good. It counts as said by you.' : 'Good. It counts as said again.'
  return after && done(say.said ?? said, [wrote(after)], say.undone)
}

export async function forget(m: Memory, say: Saying = {}): Promise<Written[] | null> {
  // As it was seen: one that somebody else forgot meanwhile is not this person's to take back.
  const answer = await act('forget it', FN.remove, at(m))
  const after = answer && readMemory(answer.memory, m.bank)
  if (!after) return null
  dropOf(m)
  put(after)
  return done(say.said ?? 'Forgotten. No chat is told it.', [wrote(after)], say.undone)
}

/** One that is not told any more is told again. */
export async function bringBack(m: Memory): Promise<Written[] | null> {
  // One that is back already would only count as said again.
  const after = await change('bring it back', m, { again: true })
  return after && done('It is back. New chats are told it.', [wrote(after)])
}

/** New words for a memory: its count, its pin and the day it was learnt stay. `landed`: in the step that shows them. */
export async function reword(m: Memory, text: string, landed: (after: Memory) => void): Promise<Written[] | null> {
  // Who it is, before the answer: the event that tells it can come first.
  const who = whoOf(m)
  const answer = await act('save it', FN.correct, {
    ...at(m),
    text,
    reason: 'reworded by the person',
    keep_count: true,
  })
  if (!answer) return null
  const said = 'Saved. New chats get the new words.'
  if (answer.corrected !== true) {
    // Its words were changed in place before, so they are not its name: they are changed in place again.
    if (answer.skipped === 'edited') {
      const after = await change('save it', m, { text })
      if (after) landed(after)
      return after && done(said, [wrote(after)])
    }
    refused(answer.skipped)
    return null
  }
  const [after, old] = [readMemory(answer.memory, m.bank), readMemory(answer.superseded, m.bank)]
  if (!after || !old) return null
  const back = become(who, old, after, landed)
  return done(said, [wrote(after), wrote(old)], undefined, back)
}

const FOLLOWS = 'Saved. The next chat follows it.'

/** Told in every chat, or only when it comes up. */
export async function pin(m: Memory, pinned: boolean, say: Saying = {}): Promise<Written[] | null> {
  const after = await change('save it', m, { pinned })
  return after && done(say.said ?? FOLLOWS, [wrote(after)], say.undone)
}

/** Told for a week from now, or until a person says otherwise. */
export async function forAWeek(m: Memory, week: boolean, say: Saying = {}): Promise<Written[] | null> {
  const after = await change('save it', m, { week })
  return after && done(say.said ?? FOLLOWS, [wrote(after)], say.undone)
}

/** Another bank tells it: who hears it changes, the memory does not. */
export async function move(m: Memory, to: string): Promise<Written[] | null> {
  const who = whoOf(m)
  const answer = await act('move it', FN.move, {
    id: m.id,
    from: m.bank,
    to,
    expected_memory: { revision: m.revision },
  })
  if (!answer) return null
  if (answer.skipped === 'text_exists') {
    toast(`${place(to).name === 'You' ? 'Every chat' : place(to).name} is told that already.`)
    return null
  }
  const [after, left] = [readMemory(answer.memory, to), readMemory(answer.left, m.bank)]
  if (answer.moved !== true || !after || !left) {
    refused(answer.skipped)
    return null
  }
  const back = become(who, left, after)
  return done(FOLLOWS, [wrote(left), wrote(after)], undefined, back)
}

/** One of two that say the same, or not the same, leaves and points to the one that stays. */
export async function keepOne(
  stays: Memory,
  leaves: Memory,
  joined: boolean,
  say: Omit<Saying, 'said'> & { said: string | ((stays: Memory) => string) },
): Promise<{ said: string; changes: Written[] } | null> {
  const answer = await act('save it', FN.supersede, {
    bank: stays.bank,
    id: leaves.id,
    superseded_by: stays.id,
    reinforce: joined,
    expected_memory: { revision: leaves.revision },
    expected_superseded_by: { revision: stays.revision },
  })
  const gone = answer && readMemory(answer.memory, stays.bank)
  if (!gone) return null
  const grown = readMemory(answer.survivor, stays.bank)
  put(gone, ...(grown ? [grown] : []))
  const said = typeof say.said === 'string' ? say.said : say.said(grown ?? stays)
  return { said, changes: done(said, [wrote(gone), ...(grown ? [wrote(grown)] : [])], say.undone) }
}

/** How a new memory is told: what the page shows, and what of it the person chose. */
export interface Telling {
  bank: string
  pinned: boolean
  week: boolean
  chose: { pinned: boolean; week: boolean }
}

/** What a new memory wrote, for its page to take it back. */
export interface Saved {
  memory: Memory
  changes: Written[]
  /** It knew these words: they count as said once more. */
  known: boolean
  /** The one whose place it took. */
  old: Memory | null
  /** The one whose place it was to take, and that is still told. */
  left: Memory | null
}

export const forWeek = (m: Memory): boolean => m.tags.includes(WEEK_TAG)

/** Words it knows, said once more: they are told as they were, but for what the person chose. */
export async function sayAgain(m: Memory, { pinned, week, chose }: Telling): Promise<Saved | null> {
  const after = await change('remember it', m, {
    again: true,
    ...(chose.pinned ? { pinned } : {}),
    ...(chose.week ? { week } : {}),
  })
  return after && { memory: after, changes: [wrote(after)], known: true, old: null, left: null }
}

/** A sentence of the person's own, in the place of another one or beside it. */
export async function remember(
  text: string,
  how: Telling,
  main: string,
  instead: Memory | null,
): Promise<Saved | null> {
  const { pinned } = how
  const week = how.week && !pinned
  const answer = await act('remember it', FN.save, {
    bank: how.bank,
    text,
    pinned,
    tags: week ? [WEEK_TAG] : [],
    // What is about the person is told in every repository.
    entities: how.bank === main ? ['user'] : [],
  })
  let memory = answer && readMemory(answer.memory, how.bank)
  if (!memory) return null
  put(memory)
  const known = answer?.created === false
  const before = memory.revision - 1
  // Forgotten once, it comes back told as it was then, and the page showed something else.
  if (!known && before >= 0 && (memory.pinned !== pinned || forWeek(memory) !== week)) {
    memory = (await change('save how it is told', memory, { pinned, week })) ?? memory
  }
  const saved: Saved = { memory, changes: [wrote(memory, before)], known, old: null, left: null }
  return instead && instead.key !== memory.key ? replaced(saved, instead) : saved
}

/** The new memory takes the place of another one; when it can't, both are told. */
export async function replaced(saved: Saved, instead: Memory): Promise<Saved> {
  const { memory } = saved
  // One of another place, or told in every chat, can't point to it: it is forgotten.
  const same = instead.bank === memory.bank && !instead.pinned
  const answer = same
    ? await act('replace the old one', FN.supersede, {
        bank: memory.bank,
        id: instead.id,
        superseded_by: memory.id,
        expected_memory: { revision: instead.revision },
      })
    : await act('replace the old one', FN.remove, at(instead))
  const gone = answer && readMemory(answer.memory, instead.bank)
  if (!gone) return { ...saved, left: instead }
  put(gone)
  return { ...saved, changes: [wrote(gone), ...saved.changes], old: instead, left: null }
}
