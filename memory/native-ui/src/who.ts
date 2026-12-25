/**
 * Which memory is which, for as long as the app runs. The worker's key is made of the words: other words and another
 * place give a memory another one, and the same sentence told again has the old one, be it the same memory or not. So
 * what has a memory in hand for longer than a step, a row, a page, the one picked, words begun for it, has it by a
 * name of its own (`Who`), and nothing but the table here says under which key that one is now.
 *
 * The day it was learnt, which the worker gives once and keeps through other words and other places, tells a memory
 * from another one under the same key.
 */

import { createSignal, untrack } from '@iii-dev/native-ui'
import { keyOf, type Memory } from './model/api'

// ── By the worker's key ─────────────────────────────────────────────────────

/** What chats can be told, by bank. */
export const [byBank, setByBank] = createSignal<Readonly<Record<string, readonly Memory[]>>>({})
/** The memories of each bank by their key: made when one is asked for, and again only for the bank that changed. */
const indexes = new WeakMap<readonly Memory[], ReadonlyMap<string, Memory>>()
/** The one that has this very key now. */
export const told = (key: string): Memory | undefined => {
  const all = byBank()[key.slice(0, key.indexOf('/'))]
  if (!all) return undefined
  let index = indexes.get(all)
  if (!index) {
    const by = new Map<string, Memory>()
    for (const m of all) by.set(m.key, m)
    indexes.set(all, by)
    index = by
  }
  return index.get(key)
}

/** The last ones that left, as they left: what somebody else did to one a person has in front of them. */
export const [lately, setLately] = createSignal<ReadonlyMap<string, Memory>>(new Map())
/** What the worker has under a key, told or not. */
export const under = (key: string): Memory | undefined => told(key) ?? lately().get(key)
export const mark = (m: Memory): string => `${m.key} ${m.revision}`

// ── By a name of its own ────────────────────────────────────────────────────

/** The name of a memory, the same wherever it goes; '': none. */
export type Who = string
interface Held {
  /** Where it is now. */
  key: string
  /** Where it was before that, when it went here or words begun for it went with it. */
  was: string
  /** As it was seen last. */
  m: Memory
  /** It was told then: when it is not under its key any more, it left. */
  told: boolean
  /** Its own key, while another memory has that: it is told by nobody then, and is only here. */
  own: string
}
const table = new Map<Who, Held>()
/** Two names that turned out to be of one memory: the first goes by the second. */
const same = new Map<Who, Who>()
/** Who was where, by the key and the day it was learnt. */
const names = new Map<string, Who>()
const asOf = (key: string, first: number): string => `${key} ${first}`
/** Who left a key for another one, while nobody else is told by it. */
const from = new Map<string, Who>()
/** What was left behind there: it is told under another key, so it is not one that was forgotten. */
const behind = new Map<string, Who>()
/** Changes when one of them goes elsewhere. */
const [turn, setTurn] = createSignal(0)

/** Words begun for a memory, and that memory as the person read it last. */
export interface Begun {
  readonly who: Who
  readonly from: Memory
}
let begun: () => readonly Begun[] = () => []
let settled = (): void => {}
/** `after`: with each reading, once it is known who is where. */
export function followsWords(all: () => readonly Begun[], after: () => void): void {
  begun = all
  settled = after
}
export const words = (): readonly Begun[] => begun()

const real = (who: Who): Who => {
  let at = who
  for (let next = same.get(at); next !== undefined; next = same.get(at)) at = next
  return at
}
const has = (who: Who): boolean => begun().some((w) => real(w.who) === who)

let made = 0
/** The name of a memory, told or not: the one it has, or its first. */
export function whoOf(m: Memory): Who {
  const known = names.get(asOf(m.key, m.first))
  const who = known === undefined ? '' : real(known)
  // It went on from here: the one that is here now is told a second time.
  if (table.get(who)?.key === m.key) return who
  const name = String(++made)
  table.set(name, { key: m.key, was: '', m, told: untrack(() => told(m.key)) !== undefined, own: '' })
  names.set(asOf(m.key, m.first), name)
  return name
}

/** It as it is now, told or not; null: nobody has that name. */
export function whatIs(who: Who): Memory | null {
  turn()
  const held = table.get(real(who))
  if (!held) return null
  const m = under(held.key)
  return m?.first === held.m.first ? m : held.m
}
/** It, while it is told. */
export function toldOf(who: Who): Memory | null {
  const m = whatIs(who)
  return m && told(m.key) === m ? m : null
}
export const isIt = (who: Who, m: Memory | null): boolean => {
  const now = whatIs(who)
  return m !== null && now?.key === m.key && now.first === m.first
}
export const isSame = (a: Who, b: Who): boolean => real(a) === real(b)

/** The memory of a key: the one told by it, or the one that had it and went on from there; null: none is told. */
export function memory(key: string): Memory | null {
  turn()
  const who = from.get(key)
  return told(key) ?? (who === undefined ? null : toldOf(who))
}
/** Who that is, or was as it left; '': it was never read. */
export function whoAt(key: string): Who {
  const m = memory(key) ?? lately().get(key)
  if (m) return whoOf(m)
  for (const [who, held] of table) if (held.key === key) return who
  return ''
}

/** Whether the worker has another memory under the key of this one. */
export const isAside = (m: Memory): boolean => m.key.includes(ASIDE)
const ASIDE = '~'
/** The key of this one is `by`'s now. The worker has no record of it any more. */
function aside(who: Who, held: Held, by: Memory): void {
  const { first } = held.m
  const id = `${by.id}${ASIDE}${first}`
  const key = keyOf(by.bank, id)
  const m = { ...held.m, key, bank: by.bank, id, gone: by.written, into: by.id }
  Object.assign(held, { key, m, told: false, own: by.key })
  names.set(asOf(key, first), who)
}

/** This memory is `to` now: other words, another place, or what it was before. All that has it goes with it. */
export function goes(who: Who, to: Memory): void {
  untrack(() => {
    const me = real(who)
    const held = table.get(me)
    if (!held) return
    const as = asOf(to.key, to.first)
    const there = real(names.get(as) ?? '')
    const other = table.get(there)
    if (other && there !== me && other.key === to.key) {
      // It was read there already. With words begun for both, each keeps its own.
      if (has(me) && has(there)) aside(there, other, to)
      else {
        same.set(there, me)
        table.delete(there)
      }
    }
    const left = under(held.key)
    // Another one's: this one has left nothing there.
    if (held.key !== to.key && left?.first === held.m.first) {
      behind.set(mark(left), me)
      from.set(held.key, me)
    }
    from.delete(to.key)
    const was = held.key === to.key || held.own ? held.was : held.key
    Object.assign(held, { key: to.key, was, m: to, told: told(to.key) !== undefined, own: '' })
    names.set(as, me)
    setTurn((n) => n + 1)
  })
}

/**
 * After the memories here changed, in the same step: who is where. A key that is another memory's now is not a way to
 * the one that had it, which goes aside, with all that has it, until the key is its own again.
 */
export function settle(now: number): void {
  untrack(() => {
    let changed = false
    for (const [who, held] of table) {
      if (held.own) continue
      const m = under(held.key)
      if (m?.first === held.m.first) {
        held.m = m
        held.told = m.gone === null
      } else if (m) {
        // Its new words were taken back, in one write with what they had taken the place of.
        const before = held.was ? told(held.was) : undefined
        if (before?.first === held.m.first && before.written === m.written) goes(who, before)
        else aside(who, held, m)
        changed = true
      } else if (held.told) {
        held.m = { ...held.m, gone: now }
        held.told = false
        changed = true
      }
    }
    for (const [who, held] of table) {
      // With what took the key gone on, or taken back.
      const m = held.own ? under(held.own) : undefined
      if (m?.first === held.m.first) goes(who, m)
    }
    // Told again there: that is no way to another one any more.
    for (const key of [...from.keys()]) if (told(key)) from.delete(key)
    if (changed) setTurn((n) => n + 1)
  })
}
/** The same after a reading, and the words go with the memory they were begun for. */
export function settleAll(now: number): void {
  settle(now)
  untrack(() => settled())
}

/** Of ones that were not told any more, those that still are not, and the ones that only words begun for them have. */
export function stillGone(all: readonly Memory[]): readonly Memory[] {
  turn()
  const more = begun().flatMap(({ who }) => {
    const m = whatIs(who)
    return m && m.gone !== null && !all.some((x) => x.key === m.key) ? [m] : []
  })
  const left = (m: Memory) => {
    const who = behind.get(mark(m))
    return !told(m.key) && !(who !== undefined && toldOf(who))
  }
  return [...more, ...all.filter(left)]
}
