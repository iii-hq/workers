/** How the words look in the field while they are written: as they will in the conversation. */
import type { LookRun, TextLook } from '@iii-dev/native-ui'
import { type As, lookOf } from '../../ui/src/look'
import { calledBy } from '../../ui/src/names'
import type { Names } from '../../ui/src/parse'
import { conversations, people } from './state'
import { emoji } from './writing'

/** The app stops a script that works for long: a longer text is read when it is sent. */
const MOST = 4000
/** Marks that nothing closes are looked for to the end of their line, each anew: a longer one stays as it is typed. */
const LINE = 1500
/** The app takes so many. */
const RUNS = 500

const names = (): Names => ({
  people: calledBy(people()),
  channels: new Set(conversations().flatMap((c) => (c.kind === 'direct' ? [] : [c.title.toLowerCase()]))),
  emoji: new Set(emoji().map((e) => e.name)),
})

const as = (look: As): TextLook => (look === 'del' ? 'strike' : look)

export function looksOf(text: string): LookRun[] {
  if (text.length > MOST || !/[*_~`@#:[>/\d.-]/.test(text)) return []
  const lines = text.split('\n').map((line) => (line.length > LINE ? ' '.repeat(line.length) : line))
  const runs: LookRun[] = []
  const open = new Map<TextLook, LookRun>()
  let from = 0
  for (const part of lookOf(lines.join('\n'), names()) ?? []) {
    const to = from + part.text.length
    for (const look of part.as) {
      const last = open.get(as(look))
      // What goes on is one of them: a name in bold does not end the bold.
      if (last?.to === from) last.to = to
      else {
        const run = { from, to, as: as(look) }
        open.set(run.as, run)
        runs.push(run)
      }
    }
    from = to
  }
  return runs.slice(0, RUNS)
}
