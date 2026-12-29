import type { ItemAnswer } from '../../types'
import { webUrl } from '../ServiceLink'

export const WATCH_DAYS = 7

/** One line that can't end or change the sentence it stands in, with nothing
 * in it that nobody sees. */
const oneLine = (text: string) => text.replace(/[\s\p{C}`]+/gu, '')

/** Its address alone. What it says was written by others: the agent reads that
 * itself, and nothing of it stands here as if the person had written it. */
const addressOf = ({ item }: ItemAnswer) =>
  oneLine(webUrl(item.url) ?? item.id)

/** What a chat about it begins with; the person writes on below. */
export const startText = (answer: ItemAnswer) => `${addressOf(answer)}\n\n`

/** The `babysit` skill watches by the worker's own events, and stops there. */
export function watchText(answer: ItemAnswer): string {
  const end = answer.item.kind === 'issue' ? 'closed' : 'merged or closed'
  // The skill takes a week when nobody names an end; here it can be changed.
  return `Babysit ${addressOf(answer)} until it is ${end}, for ${WATCH_DAYS} days at most.`
}
