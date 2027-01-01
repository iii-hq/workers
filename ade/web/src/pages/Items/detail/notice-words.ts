import { clockTime } from '../list/words'
import type { ItemAnswer, Problem } from '../types'
import { ago } from './Ago'

const PARTS: Record<string, string> = {
  checks: 'the checks',
  labels: 'the labels',
  ties: 'what it is tied to',
  reviewers: 'the reviewers',
  approvals: 'the approvals',
  comments: 'the comments',
}

/** `again`: trying again can help. `there`: only the service has it. */
export type Help = 'again' | 'there'

/** What the answer says is missing, and what helps (`unread`, `more`). */
export function missingWords(
  { unread, more }: Pick<ItemAnswer, 'unread' | 'more'>,
  service: string,
): { text: string; help: Help }[] {
  return unread.map((part) => {
    if (part === 'own_unsent_review')
      return {
        text: `A review you began on ${service} isn't sent yet.`,
        help: 'there',
      }
    if (part === 'threads')
      return {
        text: `${more ? `${more} ${more === 1 ? 'conversation' : 'conversations'}` : 'Some conversations'} on the code couldn't be loaded, so not all that was said is here.`,
        help: 'there',
      }
    return {
      text: `Not all could be loaded: ${PARTS[part] ?? part.replaceAll('_', ' ')}.`,
      help: 'again',
    }
  })
}

/** The problem in a sentence, with the time when it can go on. */
export function problemWords(
  { code, message, retry_at }: Problem,
  service: string,
  now: number,
): string {
  if (code !== 'rate_limited') return message
  return retry_at && Date.parse(retry_at) > now
    ? `${service} allows no more until ${clockTime(retry_at, now)}.`
    : `${service} allows no more for now.`
}

export interface Notice {
  key: string
  text: string
  signInUrl?: string
  help?: Help
}

/** Why what is on the screen isn't all, or isn't new. */
export function noticesOf(
  answer: ItemAnswer,
  /** Reading it again has failed. */
  failed: Problem | null,
  service: string,
  now: number,
): Notice[] {
  const old = failed ?? answer.late?.problem
  const since = failed ? answer.read_at : answer.late?.since
  const of = (problem: Problem, after = ''): Notice => ({
    key: `${problem.code} ${problem.message}`,
    text: problemWords(problem, service, now) + after,
    ...(problem.sign_in_url ? { signInUrl: problem.sign_in_url } : {}),
    // Before the limit is over, asking again changes nothing.
    ...(problem.code === 'rate_limited' ? {} : { help: 'again' as const }),
  })
  const all = [
    ...(old && since ? [of(old, ` This is from ${ago(since, now)}.`)] : []),
    ...answer.problems.map((problem) => of(problem)),
    ...missingWords(answer, service).map((missing) => ({
      key: missing.text,
      ...missing,
    })),
  ]
  // What makes an answer old is often among its problems too.
  return all.filter(
    ({ key }, index) => all.findIndex((one) => one.key === key) === index,
  )
}
