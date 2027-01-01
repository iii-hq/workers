import { YOU } from '../../../../memory/native-ui/test/data'
import { app, elsewhere, world } from '../../../../memory/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

const LEARNT = [
  'Ana drinks her coffee before the first meeting, never during it.',
  'Ana wants the numbers on a dashboard big enough to read from across the kitchen.',
  'Ana names branches after the ticket, never after the feature.',
  'Ana prefers one long walk to three short ones.',
]

export async function start(): Promise<Sim> {
  const w = world()
  const host = await app(w)
  let n = 0
  return {
    stage: host as unknown as Stage,
    acts: [
      {
        label: 'Teach it something',
        run: () => {
          const text = LEARNT[n % LEARNT.length]
          n += 1
          return elsewhere(host, w, 'memory::save', { bank: YOU, text, topic: 'home' })
        },
      },
    ],
  }
}
