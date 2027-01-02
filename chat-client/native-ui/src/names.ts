/**
 * The people that a text names, as everybody sees them: "@Ana Souza" for `@ana`, and also where the whole name was
 * typed.
 */
import { iii } from '@iii-dev/native-ui'
import { calledBy, namedAt } from '../../ui/src/names'
import { plain } from '../../ui/src/plain'
import type { Message, PersonRef } from './api'
import { draws13 } from './drawn'
import { CODE, literal } from './links'
import { people } from './state'

type Named = Pick<PersonRef, 'name' | 'display_name'>

/** What stays as it is written, which is code, links and addresses, or an `@` with what follows it. */
const AT =
  /(`+)[^\n]*?[^`\n]\1(?!`)|\[[^\]\n]*\]\([^)\s]*\)|https?:\/\/[^\s<>]+|(?<![\p{L}\p{N}@_./-])@([\p{L}\p{N}][\p{L}\p{N}_.-]*)/gu
/** They name everyone who is there. */
const EVERYONE = ['channel', 'everyone', 'all', 'here']

/** Puts something in the place of each name. `put` gets the person, or none and the word that means everyone. */
function eachName(text: string, all: readonly Named[], put: (person: Named | null, word: string) => string): string {
  if (!text.includes('@')) return text
  const called = calledBy(all)
  let [out, from] = ['', 0]
  AT.lastIndex = 0
  for (let found = AT.exec(text); found; found = AT.exec(text)) {
    if (!found[2]) continue
    const at = found.index + 1
    const who = namedAt(text, at, called)
    const person = (who && all.find((p) => p.name === who.name)) ?? null
    const word = found[2].replace(/[.-]+$/u, '')
    if (!person && !EVERYONE.includes(word.toLowerCase())) continue
    out += text.slice(from, found.index) + put(person, word)
    from = AT.lastIndex = at + (who?.length ?? word.length)
  }
  return out + text.slice(from)
}

/** In a line of a list, which has no marks. */
export const named = (text: string) =>
  eachName(plain(text), people(), (person, word) => `@${person?.display_name ?? word}`)

/** What a message says in one line, or else what it carries. */
export const lineOf = (m: Pick<Message, 'text' | 'files'>) => named(m.text) || m.files.map((f) => f.name).join(', ')

export const PERSON = 'person:'

/** In Markdown: a link to their page. Whoever reads it, and everyone, stands out in bold. */
export const withNames = (text: string, all: readonly Named[], me: string | undefined) =>
  text
    .split(CODE)
    .map((part, i) =>
      i % 2
        ? part
        : eachName(part, all, (person, word) => {
            if (!person) return `**@${literal(word)}**`
            const name = `@${literal(person.display_name)}`
            // Where the app draws a name as one, nothing else is needed to find one's own.
            return `[${person.name === me && !draws13() ? `**${name}**` : name}](${PERSON}${encodeURIComponent(person.name)})`
          }),
    )
    .join('')

export const showPerson = (person: string) => void iii.nav.push('person', { person })

/** Whom such a link names. Anybody can write one, so it may be nonsense. */
export function personIn(href: string): string | null {
  if (!href.startsWith(PERSON)) return null
  try {
    return decodeURIComponent(href.slice(PERSON.length))
  } catch {
    return null
  }
}
