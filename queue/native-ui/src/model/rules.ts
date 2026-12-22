/** A named queue's rules as a person changes them, and what they come to. */

import type { JsonObject } from '@iii-dev/native-ui'
import type { Rules } from './api'
import { DAY, HOUR, MINUTE, SECOND, spanText } from './time'

/** The part of the rules this screen changes; the rest of the config goes back as it came. */
export type Form = Pick<Rules, 'tries' | 'waitMs' | 'atATime' | 'inOrderBy' | 'timeoutMs'>

export const formOf = ({ tries, waitMs, atATime, inOrderBy, timeoutMs }: Rules): Form => ({
  tries,
  waitMs,
  atATime,
  inOrderBy,
  timeoutMs,
})

/** The whole config with the form in it: what is left out of `queue::define` goes back to its default. */
export function configOf(rules: Rules, form: Form): JsonObject {
  const config: JsonObject = {
    ...rules.all,
    max_retries: form.tries - 1,
    backoff_ms: form.waitMs,
    concurrency: form.atATime,
    type: form.inOrderBy ? 'fifo' : 'standard',
    timeout_ms: form.timeoutMs,
  }
  if (form.inOrderBy) config.message_group_field = form.inOrderBy
  else delete config.message_group_field
  return config
}

/** How many of the five differ. */
export const changesOf = (rules: Rules, form: Form): number =>
  (Object.keys(form) as (keyof Form)[]).filter((k) => form[k] !== rules[k]).length

/** When each try is made after the first, at the earliest: the wait doubles. */
export function triesAt(form: Pick<Form, 'tries' | 'waitMs'>): number[] {
  const at: number[] = []
  for (let i = 0; i < form.tries; i++) at.push(form.waitMs * (2 ** i - 1))
  return at
}

/** From the first try to the last, at the least. */
export const lastsFor = (form: Pick<Form, 'tries' | 'waitMs'>): number => form.waitMs * (2 ** (form.tries - 1) - 1)

export const MAX_TRIES = 16

/** The fewest tries that go on for `span` with this wait. */
export function triesToOutlast(span: number, waitMs: number): number {
  let tries = 1
  while (tries < MAX_TRIES && lastsFor({ tries, waitMs }) < span) tries++
  return tries
}

export const OUTLAST: readonly (readonly [label: string, span: number])[] = [
  ['2 min', 2 * MINUTE],
  ['15 min', 15 * MINUTE],
  ['1 h', HOUR],
  ['a day', DAY],
]

export const WAITS: readonly number[] = [1, 2, 5, 10, 20, 30, 60, 120, 300].map((s) => s * SECOND)
export const TIMEOUTS: readonly number[] = [1, 5, 10, 30, 60].map((m) => m * MINUTE)
export const MAX_AT_A_TIME = 20
export const AT_A_TIME: readonly number[] = [1, 3, 5, 10]

/** `in order for each to`, or `in any order`. */
export const orderText = (form: Pick<Form, 'inOrderBy'>): string =>
  form.inOrderBy ? `in order for each ${form.inOrderBy}` : 'in any order'

export const triesText = (n: number): string => (n === 1 ? 'once' : `${n} times`)

export type Slot = 'tries' | 'wait' | 'atATime' | 'order' | 'timeout'

/** The rules as a sentence with the words that can be changed (a space goes between two parts by itself). */
export function sentenceOf(form: Form): (string | { id: Slot; text: string; label: string })[] {
  return [
    'Try',
    { id: 'tries', text: triesText(form.tries), label: 'How many tries' },
    // With one try there is no wait to change.
    ...(form.tries === 1
      ? ['.']
      : [', wait', { id: 'wait' as const, text: spanText(form.waitMs), label: 'The first wait' }, 'and double it.']),
    { id: 'atATime', text: `${form.atATime} at a time`, label: 'How many at a time' },
    ',',
    { id: 'order', text: orderText(form), label: 'Which one goes next' },
    ', up to',
    { id: 'timeout', text: spanText(form.timeoutMs), label: 'How long a try may take' },
    'each.',
  ]
}

/** `Tries 5 times, waits 10 s and doubles it`. */
export const shortSentence = (r: Form): (string | { id: string; text: string })[] =>
  r.tries === 1
    ? ['Tries', { id: 'tries', text: 'once' }, ', then it gives up']
    : [
        'Tries',
        { id: 'tries', text: triesText(r.tries) },
        ', waits',
        { id: 'wait', text: spanText(r.waitMs) },
        'and doubles it',
      ]
