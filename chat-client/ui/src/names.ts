/** Who an `@` names. The worker reads it the same way, and tells them of it (src/view.rs). */

import type { PersonRef } from './api'

type Named = Pick<PersonRef, 'name' | 'display_name'>

/** The people by all that stands for them after an `@`, in lower case: `ana`, and `ana souza` typed in full. */
export function calledBy(people: readonly Named[]): ReadonlyMap<string, string> {
  const all = new Map<string, string>()
  // A display name of one word is only found by the name: it can be the name of somebody else.
  for (const p of people) if (p.display_name.includes(' ')) all.set(p.display_name.toLowerCase(), p.name)
  for (const p of people) all.set(p.name.toLowerCase(), p.name)
  return all
}

const goesOn = (text: string, at: number) => /[\p{L}\p{N}]/u.test(text.charAt(at))

/**
 * Who is named at `at`, right after the `@`, and how long the name is there: the longest that fits. "Ana Souzada" is
 * not Ana Souza, and not `ana` either.
 */
export function namedAt(
  text: string,
  at: number,
  called: ReadonlyMap<string, string>,
): { name: string; length: number } | null {
  let best: { name: string; length: number } | null = null
  let another = false
  for (const [words, name] of called) {
    if (!words.includes(' ') || words.length <= (best?.length ?? 0)) continue
    if (text.slice(at, at + words.length).toLowerCase() !== words) continue
    if (goesOn(text, at + words.length)) another = true
    else best = { name, length: words.length }
  }
  if (best || another) return best
  const word = (/^[\p{L}\p{N}_.-]+/u.exec(text.slice(at, at + 120))?.[0] ?? '').replace(/[.-]+$/u, '')
  const name = called.get(word.toLowerCase())
  return name === undefined ? null : { name, length: word.length }
}
