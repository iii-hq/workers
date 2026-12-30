/**
 * The dashboards page: whole screens (examples/dash-<id>.tsx), each a different kind of day, in four sections.
 * `src/app/(show)/dashboards` draws them; their Markdown carries their source.
 */

import type { IconComponent } from '@iii-workers/icons'
import {
  Activity,
  Bot,
  Coffee,
  Flag,
  Flame,
  Leaf,
  MessageCircle,
  Mic,
  Moon,
  Music,
  Package,
  Rocket,
  Route,
  Satellite,
  Sun,
  Ticket,
  Wallet,
} from '@iii-workers/icons'
import { exampleById } from './examples'
import type { Hue } from './hues'

export interface Dashboard {
  id: string
  /** What it is called: the card's name and the page's title. */
  name: string
  /** The word that stands for it in the home's sentence. */
  word?: string
  hue: Hue
  icon: IconComponent
  line: string
  /** What is worth pressing. */
  look: string
  section: SectionId
  /** Its card is as wide as two, and draws it as a wide window does. */
  wide?: boolean
}

export type SectionId = 'work' | 'street' | 'home' | 'fun'

export const SECTIONS: { id: SectionId; title: string; line: string }[] = [
  { id: 'work', title: 'At work', line: 'Agents, releases, a night on call and the people waiting for an answer.' },
  {
    id: 'street',
    title: 'Down the street',
    line: 'A coffee shop, a van full of parcels, seats for tonight and a train to catch.',
  },
  { id: 'home', title: 'At home', line: 'The sun on the roof, the plants, the money, the run and the sleep.' },
  { id: 'fun', title: 'For fun', line: 'A match, a podcast, a rocket and a drum.' },
]

export const DASHBOARDS: Dashboard[] = [
  {
    id: 'agents',
    name: 'Agent bill',
    word: 'agents',
    hue: 'purple',
    icon: Bot,
    line: 'What the agents spent today, on which model, and who is still at it.',
    look: 'Press a day, or a model.',
    section: 'work',
    wide: true,
  },
  {
    id: 'oncall',
    name: 'On call',
    word: 'night shifts',
    hue: 'fuchsia',
    icon: Flame,
    line: 'One thing is broken. The rest of the page steps back.',
    look: 'Take it, then say it is fixed.',
    section: 'work',
  },
  {
    id: 'release',
    name: 'Release train',
    hue: 'indigo',
    icon: Rocket,
    line: 'What leaves on Friday, what is late, and what if one more agent helps.',
    look: 'Add an agent and watch the date move.',
    section: 'work',
  },
  {
    id: 'support',
    name: 'Support desk',
    hue: 'cyan',
    icon: MessageCircle,
    line: 'Who has waited longest comes first, whatever the inbox says.',
    look: 'Answer the first one.',
    section: 'work',
    wide: true,
  },
  {
    id: 'coffee',
    name: 'Coffee shop',
    word: 'coffee',
    hue: 'orange',
    icon: Coffee,
    line: 'Today against last Tuesday, the busy hours, and the beans that run out by Friday.',
    look: 'Press an hour of the week. Order more beans.',
    section: 'street',
    wide: true,
  },
  {
    id: 'deliveries',
    name: 'Deliveries',
    word: 'parcels',
    hue: 'yellow',
    icon: Package,
    line: 'Three vans, each on its own road, and which one will be late.',
    look: 'Give a late stop to another van.',
    section: 'street',
  },
  {
    id: 'cinema',
    name: 'Cinema tonight',
    hue: 'pink',
    icon: Ticket,
    line: 'Every seat of every room is a square you can press.',
    look: 'Pick two seats and sell them.',
    section: 'street',
  },
  {
    id: 'station',
    name: 'Departures',
    word: 'trains',
    hue: 'cyan',
    icon: Route,
    line: 'The next trains, and which two want the same platform.',
    look: 'Move the one that would have to wait.',
    section: 'street',
    wide: true,
  },
  {
    id: 'energy',
    name: 'Home energy',
    word: 'sunshine',
    hue: 'green',
    icon: Sun,
    line: 'What the roof makes, what the house takes, and when to charge the car.',
    look: 'Turn the oven on. Slide the car’s charge.',
    section: 'home',
    wide: true,
  },
  {
    id: 'garden',
    name: 'Plants',
    word: 'plants',
    hue: 'lime',
    icon: Leaf,
    line: 'Who is thirsty, and who was watered too much.',
    look: 'Water the basil.',
    section: 'home',
  },
  {
    id: 'money',
    name: 'Money',
    word: 'money',
    hue: 'teal',
    icon: Wallet,
    line: 'One number you can spend today, and why it is that one.',
    look: 'Put more aside and see today shrink.',
    section: 'home',
  },
  {
    id: 'marathon',
    name: 'Marathon',
    word: 'marathons',
    hue: 'orange',
    icon: Activity,
    line: 'Sixteen weeks of training as blocks, and the time they add up to.',
    look: 'Finish today’s run.',
    section: 'home',
  },
  {
    id: 'sleep',
    name: 'Last night',
    hue: 'indigo',
    icon: Moon,
    line: 'The night on one line, against the thirty before it.',
    look: 'Press a stretch of the night.',
    section: 'home',
  },
  {
    id: 'football',
    name: 'Match day',
    word: 'football',
    hue: 'green',
    icon: Flag,
    line: 'The match while it is played: who presses, who scores, what is left.',
    look: 'Wait for a goal.',
    section: 'fun',
    wide: true,
  },
  {
    id: 'studio',
    name: 'Podcast studio',
    word: 'podcasts',
    hue: 'fuchsia',
    icon: Mic,
    line: 'An episode as a wave, its chapters, and the parts to cut.',
    look: 'Press play, or a chapter.',
    section: 'fun',
  },
  {
    id: 'space',
    name: 'Launch pad',
    word: 'rockets',
    hue: 'blue',
    icon: Satellite,
    line: 'A countdown that holds if you ask it to.',
    look: 'Hold the count. Poll the room.',
    section: 'fun',
  },
  {
    id: 'beats',
    name: 'Beat box',
    word: 'drums',
    hue: 'yellow',
    icon: Music,
    line: 'Five sounds, sixteen steps, and no noise at all.',
    look: 'Press the squares while it plays.',
    section: 'fun',
    wide: true,
  },
]

export const dashboardOf = (id: string): Dashboard | undefined => DASHBOARDS.find((d) => d.id === id)
export const exampleOf = (d: Dashboard) => exampleById(`dash-${d.id}`)
export const bundleOf = (d: Dashboard): string => exampleOf(d)?.bundle ?? ''
