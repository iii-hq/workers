/**
 * Where a memory is told: a bank, in a person's words. The worker knows a
 * repository by the folder it is checked out in; a bank's description that is
 * a short name (`acme/shop`) says it better.
 */

import type { Hue } from '@iii-dev/native-ui'
import type { Bank } from './api'

export interface Place {
  bank: string
  kind: 'you' | 'repository' | 'agent' | 'other'
  /** `You`, `acme/shop`, `Reviewer`. */
  name: string
  hue: Hue
  /** In "Tell it … in …": `any repository`, `acme/shop`, `the reviewer’s chats`. */
  where: string
  /** The same place as a choice: `Any repository`, `acme/shop`, `Only the reviewer`. */
  pick: string
  /** Who is told what is here. */
  who: string
  /** Over its memories: `About you`. */
  about: string
  /** Beside its rules: `In every chat`. */
  rules: string
}

/** The person and an agent have their color; repositories take these in turn. */
const REPOSITORIES: readonly Hue[] = ['teal', 'purple', 'green', 'rose']

/** The color each bank had on this device: what keeps it when others come and go. */
export type Kept = Readonly<Record<string, Hue>>

export function readKept(v: unknown): Kept {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {}
  return Object.fromEntries(Object.entries(v).filter((e): e is [string, Hue] => REPOSITORIES.includes(e[1] as Hue)))
}

const CHECKOUT = /^(.+)-[0-9a-f]{6}$/
const AGENT = 'agent-'

/** A description that is a name: one short line, no sentence. */
const named = (description: string): string | null => {
  const text = description.trim()
  return text && text.length <= 32 && !/[\n.:;,!?]/.test(text) ? text : null
}

export function placesOf(banks: readonly Bank[], main: string, kept: Kept): { places: Place[]; kept: Kept } {
  const slugs = banks.map((b) => CHECKOUT.exec(b.name)?.[1])
  const keep: Record<string, Hue> = {}
  const used = REPOSITORIES.map(() => 0)
  for (const b of banks) {
    const hue = kept[b.name]
    if (hue) used[REPOSITORIES.indexOf(hue)]++
  }
  const colour = (bank: string): Hue => {
    let hue = kept[bank]
    if (!hue) {
      const least = used.indexOf(Math.min(...used))
      used[least]++
      hue = REPOSITORIES[least]
    }
    keep[bank] = hue
    return hue
  }
  const place = (b: Bank): Place => {
    if (b.name === main) {
      return {
        bank: b.name,
        kind: 'you',
        name: 'You',
        hue: 'blue',
        where: 'any repository',
        pick: 'Any repository',
        who: 'Told in every chat, in any repository.',
        about: 'About you',
        rules: 'In every chat',
      }
    }
    if (b.name.startsWith(AGENT)) {
      const id = b.name.slice(AGENT.length)
      const name = named(b.description) ?? id.charAt(0).toUpperCase() + id.slice(1)
      return {
        bank: b.name,
        kind: 'agent',
        name,
        hue: 'amber',
        where: `the ${id}’s chats`,
        pick: `Only the ${id}`,
        who: `Told only to the agent called ${id}, wherever it works.`,
        about: 'About its work',
        rules: 'In its every chat',
      }
    }
    const slug = CHECKOUT.exec(b.name)?.[1]
    // Two folders of one name: only the whole name tells them apart.
    const own = slug && slugs.filter((s) => s === slug).length === 1 ? slug : b.name
    const name = named(b.description) ?? own
    return {
      bank: b.name,
      kind: slug ? 'repository' : 'other',
      name,
      hue: colour(b.name),
      where: name,
      pick: name,
      who: slug ? 'Told only in chats that work in this repository.' : `Told only in chats that use the bank ${name}.`,
      about: `About ${name}`,
      rules: 'In every chat here',
    }
  }
  const order = { you: 0, repository: 1, other: 2, agent: 3 }
  const sizes = new Map(banks.map((b) => [b.name, b.memories]))
  const size = (p: Place) => sizes.get(p.bank) ?? 0
  // The largest first, so that the first colors go to what a person sees most.
  const places = [...banks]
    .sort((a, b) => b.memories - a.memories || (a.name < b.name ? -1 : 1))
    .map(place)
    .sort((a, b) => order[a.kind] - order[b.kind] || size(b) - size(a))
  return { places, kept: keep }
}

/** A place that is not in the listing (yet): its bank's own name. */
export const unknownPlace = (bank: string): Place => ({
  bank,
  kind: 'other',
  name: bank,
  hue: 'none',
  where: bank,
  pick: bank,
  who: '',
  about: `About ${bank}`,
  rules: '',
})
