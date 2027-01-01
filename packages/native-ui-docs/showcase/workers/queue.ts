import { LETTERS } from '../../../../queue/native-ui/test/data'
import { app, world } from '../../../../queue/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

export async function start(): Promise<Sim> {
  const w = world({ fate: 'done' })
  const stage = (await app(w)) as unknown as Stage
  const emails = w.queues.find((q) => q.name === 'emails')
  let n = 0
  return {
    stage,
    acts: [
      {
        label: 'Make a message give up',
        run: () => {
          const from = LETTERS[n % LETTERS.length] as Record<string, unknown>
          const at = stage.clock
          n += 1
          w.dead.emails.unshift({ ...from, id: `new-${n}`, sent_at: at - 71_000, failed_at: at })
          if (emails) {
            emails.dlq_depth = (emails.dlq_depth ?? 0) + 1
            emails.failed = (emails.failed ?? 0) + 1
          }
        },
      },
    ],
    beat: {
      every: 2500,
      run: () => {
        if (!emails) return
        const done = 3 + (n % 3)
        emails.delivered = (emails.delivered ?? 0) + done
        emails.depth = Math.max(180, (emails.depth ?? 0) - done + 1)
      },
    },
  }
}
