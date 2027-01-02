import { app, leave, world } from '../../../../github/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

export async function start(): Promise<Sim> {
  const w = world()
  const stage = (await app(w)) as unknown as Stage
  return {
    stage,
    acts: [
      {
        label: 'Somebody merges one',
        // The app reads GitHub when it is opened: it is opened again to see it.
        reopens: true,
        run: () => {
          const first = w.day['github::pending {}'].order[0]
          if (first) leave(w, first.number, first.repo)
        },
      },
    ],
  }
}
