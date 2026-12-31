/**
 * Every emoji there is. They are many: the worker has them, and they are asked for when somebody looks for one. The
 * usual ones are in the app, so that something can be found also without them.
 */
import { createSignal } from '@iii-dev/native-ui'
import { EMOJI } from '../../ui/src/emoji'
import { call } from './api'

export interface Known {
  emoji: string
  names: readonly string[]
  /** All that finds it, each word after a space. */
  words: string
}
export interface Group {
  name: string
  emoji: readonly Known[]
}

/** The same one is written with and without the sign that asks for its colours. */
const bare = (emoji: string) => emoji.replace(/\uFE0F/g, '')
/** What people call the usual ones, beside their names. */
const CALLED = new Map(EMOJI.map((e) => [bare(e.emoji), e.words]))
/** The usual ones first, in the order they are listed in. */
const USUAL = new Map(EMOJI.map((e, i) => [bare(e.emoji), i]))

const known = (emoji: string, names: readonly string[], label: string): Known => ({
  emoji,
  names,
  words: ` ${[...names, label, CALLED.get(bare(emoji)) ?? ''].join(' ').replace(/_/g, ' ').toLowerCase()}`,
})
const FEW: Group[] = [{ name: '', emoji: EMOJI.map((e) => known(e.emoji, [e.words.split(' ')[0]], '')) }]

export const [groups, setGroups] = createSignal<readonly Group[]>(FEW)
/** Whether all of them are here, on their way, or cannot be had now. */
export const [standing, setStanding] = createSignal<'few' | 'asked' | 'all' | 'missing'>('few')

type Told = { groups: { name: string; emoji: { emoji: string; names: string[]; label: string }[] }[] }

/** Asks for all of them, once. After it failed it asks again. */
export async function askEmoji(): Promise<void> {
  if (standing() === 'asked' || standing() === 'all') return
  setStanding('asked')
  try {
    const told = await call<Told>('emoji::all')
    setGroups(told.groups.map((g) => ({ name: g.name, emoji: g.emoji.map((e) => known(e.emoji, e.names, e.label)) })))
    setStanding('all')
  } catch {
    setStanding('missing')
  }
}

/** Those with these words: a name as it is, then what begins so, then what has them somewhere. */
export function findEmoji(query: string): Known[] {
  const words = query
    .toLowerCase()
    .split(/[\s:_]+/)
    .filter(Boolean)
  const name = words.join('_')
  if (!name) return []
  const rank = (e: Known) => {
    if (e.emoji === query || e.names.includes(name)) return 0
    if (e.names.some((n) => n.startsWith(name))) return 1
    if (words.every((w) => e.words.includes(` ${w}`))) return 2
    // Two letters are in the middle of most words.
    return words.every((w) => w.length > 2 && e.words.includes(w)) ? 3 : 9
  }
  const usual = (e: Known) => USUAL.get(bare(e.emoji)) ?? USUAL.size
  return groups()
    .flatMap((g) => g.emoji.map((e) => ({ e, at: rank(e) })))
    .filter(({ at }) => at < 9)
    .sort((a, b) => a.at - b.at || usual(a.e) - usual(b.e) || a.e.names[0].length - b.e.names[0].length)
    .map(({ e }) => e)
}
