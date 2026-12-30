import { start as open } from '../../../../kanban/native-ui/test/fake'
import { NOW, programme } from '../../../../kanban/native-ui/test/world'
import type { Sim, Stage } from '../stage'

const ROAD = ['todo', 'in_progress', 'in_review', 'done']

export async function start(): Promise<Sim> {
  const fake = programme()
  const { host } = await open({ fake, now: NOW, mount: false, storage: { view: 'board' } })
  let n = 0
  const busy = () => [...fake.tickets.values()].filter((t) => ROAD.indexOf(t.status) >= 0 && t.status !== 'done')
  const move = () => {
    const all = busy()
    const t = all[(n * 5) % all.length]
    n += 1
    if (!t) return
    const to = ROAD[ROAD.indexOf(t.status) + 1]
    return fake.elsewhere('ticket::move', { id: t.id, status: to, position: 0 })
  }
  return {
    stage: host as unknown as Stage,
    acts: [
      { label: 'An agent moves a ticket', run: move },
      {
        label: 'An agent opens one',
        run: () => {
          n += 1
          return fake.elsewhere('ticket::create', {
            title: ['Say which key signed a payload', 'Warn before a key expires', 'Retry with a longer wait'][n % 3],
            status: 'todo',
            assignee: 'backend-engineer',
            project_id: 'webhooks',
          })
        },
      },
    ],
    beat: { every: 6000, run: move },
  }
}
