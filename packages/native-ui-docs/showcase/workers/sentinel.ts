import { app, changed, fails, world } from '../../../../sentinel/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

export async function start(): Promise<Sim> {
  const w = world()
  const host = await app(w)
  const again = async () => {
    fails(host, w, 'wh')
    await changed(host, 'wh', 'occurrence')
  }
  return {
    stage: host as unknown as Stage,
    acts: [
      { label: 'The same error again', run: again },
      {
        label: 'Ten in a row',
        run: () => {
          for (let i = 0; i < 10; i++) setTimeout(again, i * 160)
        },
      },
    ],
  }
}
