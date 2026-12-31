/** A question that is answered by pressing: how it is read out of a sentence, changed, and drawn. For both pages. */

import type { PersonRef, Question } from './api'
import { HUES, type Hue } from './hue'

export const MOST_OPTIONS = 5
const LONGEST_OPTION = 60
const LONGEST_QUESTION = 300
/** Longer than this it is a sentence with an "or" in it, not something to choose. */
const LIKE_AN_OPTION = 40

/** A question that is being made. */
export interface Asking {
  question: string
  options: string[]
  several: boolean
  count: boolean
}

const capital = (s: string) => {
  const [first = '', ...rest] = s
  return first.toUpperCase() + rest.join('')
}

const OR = /,\s*(?:or|ou)\s+|\s+(?:or|ou)\s+|,\s+/i
const HAS_OR = /[\s,](?:or|ou)\s/i
const ASKS = /^(?:when|where|who|what|which|how|quando|onde|quem|qual|quais|como|que)\b/i
const LEAD =
  /^(?:what about|how about|shall we (?:do|go with|have|use)|do you (?:want|prefer|like)|should (?:it|we) be|is it|you prefer|vocês (?:querem|preferem)|você (?:quer|prefere)|vamos de|preferem?|(?:which|what)(?: one| colou?r)?(?: goes first)?:?)\s+/i
const BEGINS_A_SENTENCE =
  /^(?:do|does|did|shall|should|can|will|is|are|have|a gente|quer|querem|vamos|podemos|prefere|fazemos) /i
const TAIL = /\s+(?:first|for .+|on .+|at .+|today|tomorrow|now|better|primeiro|para .+|pra .+|hoje|amanhã)$/i
const ARTICLE = /^(?:the|a|an|o|os|as) (?=\S)/i

/** Without the names in front: "@bia @caio when do we…". */
function withoutNames(text: string, names: readonly string[]): string {
  let left = text
  for (const name of [...names].sort((a, b) => b.length - a.length)) left = left.split(`@${name}`).join(' ')
  return left
    .split(/\s+/)
    .filter((word) => word && !word.startsWith('@'))
    .join(' ')
}

/** The sentences of a line. A point inside of "0.9.3" or "15.30" ends none. */
const sentences = (line: string): string[] => line.match(/\S.*?(?:[.!?](?=\s|$)|$)/g) ?? []

/**
 * The question in what somebody writes, when it names what there is to choose: "When do we meet, Thursday, Friday or
 * Monday?". Null when it does not. `meant`: they asked for one, so the question mark may be missing.
 */
export function choicesIn(text: string, names: readonly string[] = [], meant = false): Asking | null {
  const said = text
    .split('\n')
    .map((line) => withoutNames(line, names))
    .flatMap(sentences)
  const at = said.findIndex((s) => HAS_OR.test(s) && (meant || s.endsWith('?')))
  if (at < 0 || said[at].length > LONGEST_QUESTION) return null
  const whole = said[at].replace(/[?.!\s]+$/, '')
  const pieces = whole
    .split(OR)
    .map((piece) => piece.trim())
    .filter(Boolean)

  // What stands before the first one: a sentence of its own, the part up to a colon, or up to the first comma.
  let head = ''
  const colon = pieces[0]?.lastIndexOf(': ') ?? -1
  if (colon > 0) {
    head = pieces[0].slice(0, colon)
    pieces[0] = pieces[0].slice(colon + 2).trim()
  }
  while (pieces.length > 2 && names.some((name) => name.toLowerCase() === pieces[0].toLowerCase())) pieces.shift()
  if (!head && pieces.length > 2 && ASKS.test(pieces[0])) head = pieces.shift() as string
  if (pieces.length < 2) return null

  const bare = pieces[0].replace(LEAD, '')
  const began = bare !== pieces[0] || BEGINS_A_SENTENCE.test(bare)
  pieces[0] = bare
  if (BEGINS_A_SENTENCE.test(bare)) {
    // "Do we go red or blue": as many words as the others have.
    const words = Math.min(...pieces.slice(1).map((piece) => piece.split(' ').length))
    pieces[0] = bare.split(' ').slice(-words).join(' ')
  }
  const last = pieces.length - 1
  const kept = pieces[last].replace(TAIL, '')
  // "Red or blue first?" asks for red or blue. "Today or not today?" and "Thu at 15 or Fri at 10?" are as they are.
  if (kept && !/^(?:not|não|n[aã]o)$/i.test(kept) && !TAIL.test(pieces[0])) pieces[last] = kept

  const options: string[] = []
  for (const piece of pieces) {
    const option = capital(piece.replace(ARTICLE, ''))
    if (!option || option.length > LIKE_AN_OPTION) return null
    if (!options.some((other) => other.toLowerCase() === option.toLowerCase())) options.push(option)
  }
  if (options.length < 2 || options.length > MOST_OPTIONS) return null

  const before = said[at - 1]
  const question = head
    ? `${head}?`
    : !began && before?.endsWith('?') && before.length <= LONGEST_QUESTION
      ? before
      : `${whole}?`
  return {
    question: capital(question),
    options,
    several: false,
    count: /how many|how much|quant[oa]s/i.test(question),
  }
}

/** What "Make it" begins with when there is nothing to choose in the words: the question, and two to fill in. */
export function asked(text: string, names: readonly string[] = []): Asking {
  const found = choicesIn(text, names, true)
  if (found) return found
  const question = withoutNames(text.split('\n').join(' '), names).slice(0, LONGEST_QUESTION)
  return { question: capital(question), options: ['Yes', 'No'], several: false, count: false }
}

/** The names of a sentence, as they were written: "@bia @caio". */
function namesOf(sentence: string, names: readonly string[]): string[] {
  const found: string[] = []
  const all = [...names].sort((a, b) => b.length - a.length)
  for (let at = sentence.indexOf('@'); at >= 0; at = sentence.indexOf('@', at)) {
    const after = sentence.slice(at + 1)
    const name = all.find((name) => after.startsWith(name)) ?? /^[^\s,;:!?]*/.exec(after)?.[0] ?? ''
    if (name && !/\S/.test(sentence[at - 1] ?? ' ')) found.push(`@${name}`)
    at += 1 + name.length
  }
  return found
}

/**
 * What stays in the field when a question is made of what is written there: whom it names, and what else was said. Only
 * the sentences that the question was read from are gone, for the card has them.
 */
export function leftOver(text: string, names: readonly string[], asking: Asking): string {
  const asks = asking.question.toLowerCase()
  const isOf = (sentence: string) => {
    const bare = withoutNames(sentence, names)
    if (!bare || asks.includes(bare.toLowerCase())) return true
    const found = choicesIn(bare, [], true)
    return !!found && found.options.join('\n') === asking.options.join('\n')
  }
  const people: string[] = []
  const lines = text.split('\n').map((line) => {
    const said = sentences(line).filter((sentence) => {
      if (!isOf(sentence)) return true
      people.push(...namesOf(sentence, names))
      return false
    })
    return said.join(' ')
  })
  const rest = lines
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
  return [[...new Set(people)].join(' '), rest].filter(Boolean).join(' ')
}

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase()

/** One more to choose, when there is room for it. */
export function withOption(asking: Asking, option: string): Asking {
  const text = option.trim().slice(0, LONGEST_OPTION)
  if (!text || asking.options.length >= MOST_OPTIONS || asking.options.some((o) => same(o, text))) return asking
  return { ...asking, options: [...asking.options, text] }
}

export const withoutOption = (asking: Asking, at: number): Asking =>
  asking.options.length <= 2 ? asking : { ...asking, options: asking.options.filter((_, i) => i !== at) }

/** Whether it can go: a question, and two to five that differ. */
export function ready({ question, options }: Asking): boolean {
  const texts = options.map((option) => option.trim())
  return (
    question.trim() !== '' &&
    question.length <= LONGEST_QUESTION &&
    texts.length >= 2 &&
    texts.length <= MOST_OPTIONS &&
    texts.every(
      (text, i) => text !== '' && text.length <= LONGEST_OPTION && texts.findIndex((t) => same(t, text)) === i,
    )
  )
}

/** As it is sent: without the spaces that were left around the words. */
export const tidy = (asking: Asking): Asking => ({
  ...asking,
  question: asking.question.trim(),
  options: asking.options.map((option) => option.trim()),
})

/** The question of a message that comes back to the field. */
export const askingOf = ({ ask }: { ask: Question | null }): Asking | null =>
  ask && {
    question: ask.question,
    options: ask.options.map((option) => option.text),
    several: ask.several,
    count: ask.count,
  }

/** What "Say what to change" does: "add Tuesday", "without Friday", "how many", "several"; a longer one is the question. */
export function changed(asking: Asking, words: string): Asking {
  const said = words.trim()
  const out = /^(?:remove|without|no|drop|tira|tire|sem)\s+(.+)$/i.exec(said)
  if (out) {
    const at = asking.options.findIndex((option) => option.toLowerCase().includes(out[1].toLowerCase()))
    return at < 0 ? asking : withoutOption(asking, at)
  }
  const more = /^(?:add|and|plus|adiciona|adicione|mais|e)\s+(.+)$/i.exec(said)
  if (more) return withOption(asking, capital(more[1]))
  if (/how many|number|quant[oa]s|número/i.test(said)) return { ...asking, count: true }
  if (/several|more than one|v[aá]ri[oa]s|mais de um/i.test(said)) return { ...asking, several: true }
  if (/one each|only one|só um/i.test(said)) return { ...asking, several: false }
  if (said.endsWith('?') || said.length >= 24) return { ...asking, question: capital(said).slice(0, LONGEST_QUESTION) }
  return withOption(asking, capital(said))
}

const NAMED: Partial<Record<string, Hue>> = {
  red: 'red',
  blue: 'blue',
  green: 'green',
  pink: 'pink',
  purple: 'purple',
  yellow: 'yellow',
  orange: 'orange',
  vermelho: 'red',
  azul: 'blue',
  verde: 'green',
  rosa: 'pink',
  roxo: 'purple',
  amarelo: 'yellow',
  laranja: 'orange',
}
const TINTS: readonly Hue[] = ['orange', 'indigo', 'green', 'pink', 'cyan']

/** The colour of an option: its own when it is one, else by its place. Black letters are read on all of them. */
export const hueOfOption = (option: string, at: number): Hue =>
  NAMED[option.trim().toLowerCase()] ?? TINTS[at % TINTS.length]
export const colourOfOption = (option: string, at: number): string => HUES[hueOfOption(option, at)]

/** What stands large on it: "15" of "Thu 15:00", "14:30", "0.9.3". Null when it has no number: then the words do. */
export function figureOf(option: string): string | null {
  const number = /\d+(?:[.:h]\d+)*/.exec(option)?.[0].replace(/[:h]00$/, '')
  return number && number.length <= 5 ? number : null
}

const list = (words: string[]) =>
  words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} and ${words[words.length - 1]}`

/** The line under a question: for whom it waits, or how it stands. `short`: what a person is called where it is read. */
export function standing(question: Question, short: (person: PersonRef) => string): string {
  const { answered, waiting, count, options } = question
  if (answered === 0) return 'Nobody answered yet'
  if (waiting.length > 3) return `Waiting for ${waiting.length} people`
  if (waiting.length > 0) return `Waiting for ${list(waiting.map(short))}`
  if (count) {
    const most = Math.max(...options.map((option) => option.total))
    const first = options.filter((option) => option.total === most)
    return first.length === 1 && most > 0 ? `${first[0].text} goes first, ${most} of them` : 'More than one goes first'
  }
  return question.asked > 1 ? 'Everybody answered' : `${answered} ${answered === 1 ? 'person' : 'people'} answered`
}

/** Everybody it was put to answered. */
export const settled = (question: Question): boolean => question.asked > 0 && question.waiting.length === 0
