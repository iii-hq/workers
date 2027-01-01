/**
 * The workers page: which workers it shows, each with its own native-ui app (built from the worker's folder by
 * scripts/build-workers.mjs) and the figure it stands as.
 */

import type { IconComponent } from '@iii-workers/icons'
import { Brain, CalendarClock, Cpu, Database, GitPullRequest, Inbox, Radar, SquareKanban } from '@iii-workers/icons'
import built from '../generated/workers.json'
import type { Hue } from './hues'
import { BASE_PATH } from './site'

export interface WorkerShow {
  id: string
  name: string
  hue: Hue
  icon: IconComponent
  /** What it does, in a verb: "Plans it". */
  verb: string
  /** What it is for, in a line or two. */
  about: string
  /** Something to try on its screen. */
  look: string
  /** How tall it stands in the row, 0 to 1. */
  stands: number
}

interface Built {
  bytes: number
  catalog: number
  sha256: string
  sim: string
}
const BUILT = built as Record<string, Built>

export const WORKERS: WorkerShow[] = [
  {
    id: 'kanban',
    name: 'Kanban',
    hue: 'indigo',
    icon: SquareKanban,
    verb: 'Plans it',
    about: 'A board the agents work from. They take tickets, move them, and ask you when a choice is yours.',
    look: 'Open a ticket, or swipe to the next lane.',
    stands: 0.86,
  },
  {
    id: 'queue',
    name: 'Queue',
    hue: 'orange',
    icon: Inbox,
    verb: 'Lines it up',
    about:
      'Work that has to be done, even if the worker that does it is away. What fails is tried again, with a longer wait each time.',
    look: 'Open what gave up, and send it back.',
    stands: 0.94,
  },
  {
    id: 'cron',
    name: 'Cron',
    hue: 'yellow',
    icon: CalendarClock,
    verb: 'Does it on time',
    about: 'Functions on a schedule: every night, on Fridays at four, every 15 minutes.',
    look: 'See the whole week, and what is next.',
    stands: 0.8,
  },
  {
    id: 'state',
    name: 'State',
    hue: 'lime',
    icon: Database,
    verb: 'Keeps it',
    about: 'Values under a scope and a key, shared by every worker. Whoever observes a key hears each change.',
    look: 'Open a scope and watch it change.',
    stands: 0.9,
  },
  {
    id: 'memory',
    name: 'Memory',
    hue: 'cyan',
    icon: Brain,
    verb: 'Remembers you',
    about:
      'What the agents learned about you and your work, one plain sentence at a time. You can read it, fix it, or take it back.',
    look: 'Teach it something, then find it.',
    stands: 0.97,
  },
  {
    id: 'sentinel',
    name: 'Sentinel',
    hue: 'fuchsia',
    icon: Radar,
    verb: 'Catches what breaks',
    about: 'It groups the errors of every worker, says which are new, and can send an agent to find out why.',
    look: 'Open the problem at the top.',
    stands: 0.84,
  },
  {
    id: 'github',
    name: 'GitHub',
    hue: 'blue',
    icon: GitPullRequest,
    verb: 'Ships it',
    about: 'Pull requests and their checks, sorted by what waits for you.',
    look: 'Open a pull request and read the talk.',
    stands: 0.92,
  },
  {
    id: 'system',
    name: 'System',
    hue: 'green',
    icon: Cpu,
    verb: 'Watches the machine',
    about: 'Processor, memory, heat, disks and network of the computer the engine runs on, every second.',
    look: 'Press “Compile something big” and look at the cores.',
    stands: 0.88,
  },
]

export const workerApp = (id: string) => `${BASE_PATH}/workers/${id}.js?v=${BUILT[id]?.sha256.slice(0, 12)}`
export const workerSim = (id: string) => `${BASE_PATH}/workers/${id}.sim.js?v=${BUILT[id]?.sim.slice(0, 12)}`
export const workerBytes = (id: string) => BUILT[id]?.bytes ?? 0
