/**
 * What the calls of a conversation did to pull requests, for the message the Chat draws there. Pure: no `iii`.
 *
 * Only what a call said goes into it, and the title is somebody's own words: it is shown as they are, never as Markdown.
 */

import type { MessageCall } from '@iii-dev/native-ui'
import { type Item, obj, str } from './model/api'
import { count, mergeStep, same } from './model/say'

/** A pull request as a call left it. */
export type Told = {
  repo: string
  number: number
  /** Null when the call didn't say. */
  title: string | null
  did: 'opened' | 'draft' | 'ready' | 'merged' | 'later'
}

/** The number at the end of what gh prints as it opens one. */
const numberIn = (output: unknown): number => {
  const said = str(obj(output)?.output) ?? ''
  return Number(/\/pull\/(\d+)\/?\s*$/.exec(said)?.[1] ?? 0)
}

/** Of a call of `github::pr::create`, `ready` or `merge`; null when it did nothing, or doesn't say to which. */
export function toldBy({ fn, input, output }: MessageCall): Told | null {
  const repo = str(input.repo)
  if (!repo || obj(output)?.unchanged === true) return null
  if (fn === 'github::pr::create') {
    const number = numberIn(output)
    return number ? { repo, number, title: str(input.title), did: input.draft === true ? 'draft' : 'opened' } : null
  }
  const number = Number(input.number)
  if (!Number.isSafeInteger(number) || number < 1) return null
  if (fn === 'github::pr::merge') return { repo, number, title: null, did: input.auto === true ? 'later' : 'merged' }
  return { repo, number, title: null, did: input.undo === true ? 'draft' : 'ready' }
}

/** Each pull request once, in the order they came, as the last call about it left it. */
export function latest(told: readonly Told[]): Told[] {
  const all: Told[] = []
  for (const t of told) {
    const i = all.findIndex((o) => o.number === t.number && same(o.repo, t.repo))
    if (i < 0) all.push(t)
    else all[i] = { ...t, title: t.title ?? all[i].title }
  }
  return all
}

const DID: Record<Told['did'], string> = {
  opened: 'Open',
  draft: 'A draft',
  ready: 'Ready for review',
  merged: 'Merged',
  later: 'Merges when it passes',
}
export const didText = (t: Told): string => DID[t.did]

/** The pull requests in words: what is found, copied and read aloud. */
export const words = (told: readonly Told[]): string =>
  latest(told)
    .map((t) =>
      [`${t.repo} #${t.number}`, t.title]
        .filter(Boolean)
        .join(' ')
        .concat(`: ${didText(t)}`),
    )
    .join('\n')

/** `52 lines more, 12 less`. */
export const changeText = (more: number, less: number): string =>
  more
    ? less
      ? `${count(more, 'line')} more, ${less} less`
      : `${count(more, 'line')} more`
    : less
      ? `${count(less, 'line')} less`
      : ''

/** The strip at the end: how it stands, and the one thing to do about it. */
export interface Foot {
  text: string
  /** Why not, in a smaller line. */
  why?: string
  does?: 'merge' | 'checks'
  runs?: boolean
}
export function footOf({ card, pull, can }: Item): Foot | null {
  const { pr } = card
  if (!pr || !pull) return null
  if (card.state === 'MERGED') return { text: `Merged into ${pull.base}` }
  if (card.state !== 'OPEN') return { text: 'Closed without merging' }
  if (pr.conflicts) return { text: `Conflicts with ${pull.base}` }
  const { total, running, failed, cancelled } = pr.checks
  if (failed + cancelled) return { text: `${failed + cancelled} of ${count(total, 'check')} failed`, does: 'checks' }
  if (running)
    return {
      text: `${count(running, 'check')} to go`,
      why: pull.autoMethod ? `Then it goes into ${pull.base} by itself` : undefined,
      runs: true,
    }
  const passed = total === 1 ? 'Its check passed' : total ? `All ${total} checks passed` : ''
  if (pr.draft) return { text: 'Still a draft', why: passed || undefined }
  if (pull.inQueue) return { text: `In the queue of ${pull.base}` }
  const next = mergeStep(card, pull, can)
  if (next.step === 'merge') return { text: passed || 'Ready to merge', does: 'merge' }
  // With nothing to say but that a rule holds it, that is the line.
  const why = next.why.replace(/^Not yet: (.)/, (_, c: string) => c.toUpperCase())
  return passed ? { text: passed, why: why || undefined } : why ? { text: why } : null
}
