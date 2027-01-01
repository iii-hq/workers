/** The projects of Acme, a shop that does not exist: five projects, what is left of them, and the days they are due and land. */
import type {
  Block,
  BlockState,
  Face,
  Hue,
  IconName,
  Part,
  RingArc,
  SpanItem,
  TimelineSpan,
  TimelineSpanTrack,
  Tone,
} from '@iii-dev/native-ui'

const DAY = 86_400_000
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

/** Noon UTC of the day `days` from today: the same day in every zone but the farthest. */
export const dayOf = (now: number, days: number) => (Math.floor(now / DAY) + days) * DAY + DAY / 2
/** `Dec 20`. */
export function dateOf(at: number): string {
  const d = new Date(at)
  return `${MONTHS[d.getUTCMonth()]} ${d.getUTCDate()}`
}
export const daysOf = (n: number) => `${n} ${n === 1 ? 'day' : 'days'}`
export const lateOf = (off: number) =>
  off > 0 ? `${daysOf(off)} late` : off < 0 ? `${daysOf(-off)} early` : 'on the day'

/** How something goes: its words, their tone and their icon. */
export interface Health {
  text: string
  tone: Tone
  icon: IconName
}
export const healthOf = (off: number): Health => ({
  text: lateOf(off),
  tone: off > 0 ? 'attention' : 'success',
  icon: off > 0 ? 'triangle-alert' : 'circle-check',
})

// ── People ──────────────────────────────────────────────────────────────────

export const WHO: Record<string, Face> = {
  be: { name: 'Backend Engineer', icon: 'bot', hue: 'blue' },
  fe: { name: 'Frontend Engineer', icon: 'bot', hue: 'teal' },
  qa: { name: 'QA Engineer', icon: 'bot', hue: 'purple' },
  pm: { name: 'Product Manager', icon: 'bot', hue: 'green' },
  you: { name: 'You', icon: 'user' },
}

// ── Tickets of Webhooks v2 ──────────────────────────────────────────────────

export interface Ticket {
  key: string
  title: string
  state: BlockState
  milestones: string[]
  who?: string
  /** What happens to it now, and since how many minutes. */
  now?: string
  since?: number
  ask?: boolean
}

const ticket = (
  n: number,
  title: string,
  state: BlockState,
  milestones: string,
  more: Partial<Ticket> = {},
): Ticket => ({
  key: `KAN-${n}`,
  title,
  state,
  milestones: milestones.split(' '),
  ...more,
})

const DONE: [number, string, string][] = [
  [31, 'Retry a failed delivery with backoff', 'rp'],
  [32, 'Stop retrying after 24 hours', 'rp'],
  [33, 'Stop at 410 Gone', 'rp'],
  [34, 'Keep the order of deliveries', 'rp'],
  [35, 'A random pause between retries', 'rp'],
  [36, 'Retry by hand from the delivery log', 'rp'],
  [37, 'Pause an endpoint that keeps failing', 'rp'],
  [38, 'E-mail the owner of a paused endpoint', 'rp'],
  [39, 'Dead letters keep the whole payload', 'rp'],
  [40, 'Replay the dead letters of one endpoint', 'rp'],
  [41, 'Count the retries of each endpoint', 'rp'],
  [42, 'A timeout counts as a failed try', 'rp'],
  [43, 'Load test: 10,000 retries at once', 'rp'],
  [44, 'Write down the retry policy', 'rp'],
  [45, 'Create a signing key per endpoint', 'sp'],
  [46, 'Store signing keys encrypted', 'sp'],
  [47, 'Sign the raw body, not the parsed one', 'sp'],
  [49, 'List every place a payload is stored', 'sa'],
  [48, 'Add the timestamp to the signature', 'sp'],
  [50, 'Take payloads out of the error logs', 'sa'],
  [52, 'Compare signatures in constant time', 'sp sa'],
  [51, 'Show the signing key only once', 'sp'],
  [55, 'Refuse a key shorter than 32 bytes', 'sp'],
  [56, 'Limit the tries to read a signing key', 'sa'],
]

/** In the order of a row of blocks: done, what asks, in review, in progress, to do. */
export const TICKETS: Ticket[] = [
  ...DONE.map(([n, title, milestones]) => ticket(n, title, 'done', milestones)),
  ticket(58, 'Sign webhook payloads with HMAC-SHA256', 'review', 'sp sa', {
    who: 'be',
    ask: true,
    now: 'How long should both keys work?',
    since: 18,
  }),
  ticket(61, 'Show the retry budget of each endpoint', 'review', 'ga', { who: 'fe', now: 'Ready for you', since: 40 }),
  ticket(62, 'Rotate signing keys without downtime', 'doing', 'sp sa', {
    who: 'be',
    now: 'Writing the overlap test',
    since: 4,
  }),
  ticket(64, 'Verify signatures in the Node SDK', 'doing', 'sp', {
    who: 'fe',
    now: 'Running the tests, 61 of 96',
    since: 11,
  }),
  ticket(66, 'Document the signature header', 'doing', 'sp', { who: 'pm', now: 'Writing the header page', since: 2 }),
  ticket(70, 'Attack the delivery endpoint from outside', 'doing', 'sa', {
    who: 'qa',
    now: 'Trying 40 broken payloads',
    since: 26,
  }),
  ticket(67, 'Refuse a payload older than 5 minutes', 'todo', 'sp', { who: 'be', now: 'After KAN-58' }),
  ticket(71, 'Keep a record of who read a signing key', 'todo', 'sa', { who: 'be' }),
  ticket(72, 'Choose the audit firm', 'todo', 'sa', { who: 'you', now: 'Yours, due Friday', since: 4320 }),
  ticket(73, 'Fix what the audit finds', 'todo', 'sa'),
  ticket(75, 'Delivery chart for the last 30 days', 'todo', 'ga', { who: 'fe' }),
  ticket(76, 'Filter deliveries by status', 'todo', 'ga', { who: 'fe' }),
  ticket(79, 'What an endpoint with no deliveries shows', 'todo', 'ga', { who: 'fe' }),
  ticket(80, 'Export deliveries as CSV', 'todo', 'ga'),
  ticket(81, 'Show the payload beside its signature', 'todo', 'ga'),
  ticket(82, 'Invite a teammate to one endpoint', 'todo', 'ga'),
  ticket(83, 'Keyboard shortcuts in the delivery log', 'todo', 'ga'),
  ticket(84, 'Announce the dashboard', 'todo', 'ga'),
]

export const ticketsOf = (milestone: string) => TICKETS.filter((t) => t.milestones.includes(milestone))
export const blockOf = (t: Ticket): Block => ({
  id: t.key,
  state: t.state,
  label: t.now ? `${t.title}. ${t.now}` : t.title,
  ...(t.ask && { ask: true }),
  ...(t.state === 'doing' && { live: true }),
})
const itemOf = (t: Ticket): SpanItem => ({
  id: t.key,
  state: t.state,
  label: t.title,
  ...(t.ask && { ask: true }),
  ...(t.state === 'doing' && t.who && { who: WHO[t.who] }),
})

// ── Projects ────────────────────────────────────────────────────────────────

export interface Milestone {
  id: string
  name: string
  /** Its number in the project, from 1. */
  n: number
  /** Days from today. */
  from: number
  due: number
  lands: number
  done: number
  review: number
  doing: number
  all: number
  who?: string[]
}
export interface Project {
  id: string
  name: string
  hue: Hue
  health: Health
  done: number
  review: number
  doing: number
  all: number
  /** How many wait for the person. */
  asks: number
  /** Done in each of the last 14 days, the last 7 this week. */
  days: number[]
  milestones: Milestone[]
  /** Who works on it, with no milestone to stand on. */
  who?: string[]
}

type Row = [
  id: string,
  name: string,
  from: number,
  due: number,
  lands: number,
  done: number,
  review: number,
  doing: number,
  all: number,
  who?: string,
]
const milestones = (...rows: Row[]): Milestone[] =>
  rows.map(([id, name, from, due, lands, done, review, doing, all, who], i) => ({
    ...{ id, name, n: i + 1, from, due, lands, done, review, doing, all },
    ...(who && { who: who.split(' ') }),
  }))

export const PROJECTS: Project[] = [
  {
    id: 'webhooks',
    name: 'Webhooks v2',
    hue: 'blue',
    health: healthOf(4),
    ...{ done: 24, review: 3, doing: 4, all: 44, asks: 3 },
    days: [2, 1, 1, 0, 0, 0, 1, 2, 1, 1, 0, 0, 1, 0],
    milestones: milestones(
      ['rp', 'Retry policy', -36, -14, -14, 14, 0, 0, 14],
      ['sp', 'Signed payloads', -14, 5, 7, 7, 1, 3, 12, 'be'],
      ['sa', 'Security audit', -8, 15, 13, 4, 1, 2, 10, 'qa'],
      ['ga', 'Dashboard GA', -1, 21, 25, 0, 1, 0, 9],
    ),
  },
  {
    id: 'billing',
    name: 'Billing migration',
    hue: 'purple',
    health: healthOf(8),
    ...{ done: 19, review: 2, doing: 5, all: 50, asks: 1 },
    days: [2, 1, 1, 1, 2, 0, 1, 1, 1, 2, 0, 0, 1, 1],
    milestones: milestones(
      ['wb', 'Write to both', -34, -13, -13, 13, 0, 0, 13],
      ['rb', 'Read from both', -13, 4, 12, 6, 2, 5, 16, 'be'],
      ['so', 'Switch over', 5, 27, 35, 0, 0, 0, 14],
      ['cu', 'Clean up', 27, 38, 46, 0, 0, 0, 7],
    ),
  },
  {
    id: 'mobile',
    name: 'Mobile onboarding',
    hue: 'teal',
    health: healthOf(-1),
    ...{ done: 35, review: 1, doing: 2, all: 43, asks: 0 },
    days: [1, 2, 1, 1, 1, 0, 1, 2, 1, 2, 2, 1, 0, 1],
    milestones: milestones(
      ['fr', 'First run', -46, -28, -28, 18, 0, 0, 18],
      ['ac', 'Accounts', -28, -12, -12, 14, 0, 0, 14],
      ['ld', 'Last details', -12, 8, 7, 3, 1, 2, 11, 'fe'],
    ),
  },
  {
    id: 'search',
    name: 'Search v2',
    hue: 'rose',
    health: { text: 'Quiet for 5 days', tone: 'muted', icon: 'clock' },
    ...{ done: 4, review: 0, doing: 2, all: 26, asks: 0 },
    days: [1, 0, 1, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0],
    milestones: milestones(
      ['ix', 'Index', -9, 13, 13, 4, 0, 2, 9],
      ['rk', 'Ranking', 14, 32, 32, 0, 0, 0, 10],
      ['oa', 'Open to all', 33, 46, 46, 0, 0, 0, 7],
    ),
  },
  {
    id: 'docs',
    name: 'Docs site',
    hue: 'none',
    health: { text: 'No milestones yet', tone: 'muted', icon: 'clock' },
    ...{ done: 12, review: 1, doing: 1, all: 20, asks: 0 },
    days: [1, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0],
    milestones: [],
    who: ['pm'],
  },
]
export const [WEBHOOKS, BILLING, MOBILE, SEARCH, DOCS] = PROJECTS

/** What a project and a milestone both have. */
type Counted = Pick<Milestone, 'done' | 'review' | 'doing' | 'all'>

export const parts = (done: number, review = 0, doing = 0, todo = 0): Part[] =>
  (Object.entries({ done, review, doing, todo }) as [BlockState, number][])
    .filter(([, value]) => value > 0)
    .map(([state, value]) => ({ state, value }))
export const partsOf = (m: Counted) => parts(m.done, m.review, m.doing, m.all - m.done - m.review - m.doing)
export const percentOf = (m: Counted) => Math.round((m.done / m.all) * 100)
export const isDone = (m: Counted) => m.done === m.all
/** What it is at now: the first that isn't done. */
export const currentOf = (p: Project) => p.milestones.find((m) => !isDone(m))

export const wordsOf = (now: number, m: Milestone) =>
  isDone(m) ? `Done ${dateOf(dayOf(now, m.lands))}` : lateOf(m.lands - m.due)

export const arcsOf = (p: Project): RingArc[] =>
  p.milestones.map((m) => ({
    id: m.id,
    n: m.n,
    label: `${m.name}, ${isDone(m) ? 'done' : lateOf(m.lands - m.due)}`,
    parts: partsOf(m),
  }))

/** The blocks of a milestone: its tickets where they are known, else its counts. */
export function blocksOf(m: Milestone): Block[] {
  const tickets = ticketsOf(m.id)
  if (tickets.length) return tickets.map(blockOf)
  return partsOf(m).flatMap(({ state, value }) => Array.from({ length: value }, () => ({ state })))
}

// ── Timelines ───────────────────────────────────────────────────────────────

const spanOf = (now: number, m: Milestone, note: string): TimelineSpan => {
  const late = m.lands > m.due
  return {
    id: m.id,
    from: dayOf(now, m.from),
    to: dayOf(now, m.due),
    due: dayOf(now, m.due),
    lands: dayOf(now, m.lands),
    ...(late && { note, noteTone: 'attention' }),
    a11y: `${m.name}, ${m.done} of ${m.all} done, due ${dateOf(dayOf(now, m.due))}, ${wordsOf(now, m)}`,
  }
}

/** Every project, a lane each, its milestones as capsules. */
export const projectTracks = (now: number): TimelineSpanTrack[] =>
  PROJECTS.map((p) => ({
    id: p.id,
    label: p.name,
    hue: p.hue,
    end: `${percentOf(p)}%`,
    parts: partsOf(p),
    total: p.all,
    detail: p.health.text,
    detailTone: p.health.tone,
    detailIcon: p.health.icon,
    ...(p.asks && { asks: p.asks }),
    spans: p.milestones.length
      ? p.milestones.map((m) => ({
          ...spanOf(now, m, `${dateOf(dayOf(now, m.lands))}, ${lateOf(m.lands - m.due)}`),
          label: m.name,
          detail: `${m.done}/${m.all}`,
          parts: partsOf(m),
          total: m.all,
          ...(m.who && { who: m.who.map((w) => WHO[w]) }),
        }))
      : [{ id: 'all', open: true, from: dayOf(now, -22), who: p.who?.map((w) => WHO[w]), a11y: 'No milestones yet' }],
  }))

/** One project, a lane for each milestone, a block for each ticket. */
export const milestoneTracks = (now: number, p: Project): TimelineSpanTrack[] =>
  p.milestones.map((m) => ({
    id: m.id,
    n: m.n,
    label: m.name,
    hue: p.hue,
    lead: `${m.done} of ${m.all}`,
    detail: wordsOf(now, m),
    detailTone: m.lands > m.due ? 'attention' : 'success',
    detailIcon: m.lands > m.due ? 'triangle-alert' : 'circle-check',
    spans: [{ ...spanOf(now, m, `Lands ${dateOf(dayOf(now, m.lands))}`), items: ticketsOf(m.id).map(itemOf) }],
  }))

// ── What waits, and what goes on ────────────────────────────────────────────

export interface Waiting {
  key: string
  project: Project
  by: string
  title: string
  since: number
  options?: string[]
  act?: string
}
export const WAITING: Waiting[] = [
  {
    key: 'KAN-58',
    project: WEBHOOKS,
    by: 'Backend Engineer asks',
    title: 'How long should both keys work?',
    since: 18,
    options: ['7 days', '30 days', '90 days'],
  },
  {
    key: 'KAN-61',
    project: WEBHOOKS,
    by: 'Ready for you',
    title: 'Show the retry budget of each endpoint',
    since: 40,
    act: 'Check',
  },
  {
    key: 'KAN-77',
    project: BILLING,
    by: 'Backend Engineer asks',
    title: 'Read from both, or only from the new one?',
    since: 120,
    act: 'Answer',
  },
  {
    key: 'KAN-72',
    project: WEBHOOKS,
    by: 'Yours, due Friday',
    title: 'Choose the audit firm',
    since: 4320,
    act: 'Open',
  },
]

export interface Work {
  who: string
  title: string
  detail: string
  project: Project
  since: number
}
export const WORKING: Work[] = [
  {
    who: 'be',
    title: 'Writing the overlap test',
    detail: 'Rotate signing keys without downtime',
    project: WEBHOOKS,
    since: 4,
  },
  {
    who: 'qa',
    title: 'Trying 40 broken payloads',
    detail: 'Attack the delivery endpoint from outside',
    project: WEBHOOKS,
    since: 26,
  },
  { who: 'be', title: 'Copying the invoices of 2024', detail: 'Fill the new tables', project: BILLING, since: 60 },
  { who: 'fe', title: 'Animating the last step', detail: 'The end of the first run', project: MOBILE, since: 9 },
  { who: 'pm', title: 'Writing the quickstart', detail: 'Ten minutes to the first call', project: DOCS, since: 3 },
]
export const NEWS: { who: string; what: string; title: string; project: Project; since: number }[] = [
  { who: 'fe', what: 'Moved to review', title: 'Animate the progress step', project: MOBILE, since: 2 },
  { who: 'qa', what: 'Finished', title: 'Compare 2,000 invoices', project: BILLING, since: 6 },
  { who: 'be', what: 'Asks you', title: 'Sign webhook payloads with HMAC-SHA256', project: WEBHOOKS, since: 18 },
  { who: 'be', what: 'Finished', title: 'Limit the tries to read a signing key', project: WEBHOOKS, since: 60 },
]

/** Tickets done each day of 16 weeks, Monday to Sunday; the last week has two days so far. */
export const PULSE: number[] = Array.from({ length: 16 * 7 }, (_, i) => {
  const week = Math.floor(i / 7)
  const day = i % 7
  const rest = day === 3 || day === 4 ? 0.4 : 1
  return Math.round(((i * 7 + week * 5 + (i % 3) * 4) % 9) * rest * (week > 11 ? 1 : 0.75))
})
export const TODAY = 15 * 7 + 1

/** Webhooks v2, every 4 days since the start of November: all its tickets, and the ones done. */
export const BURNUP = {
  all: [38, 38, 38, 40, 40, 40, 41, 41, 43, 43, 44, 44],
  done: [0, 1, 2, 4, 6, 9, 11, 13, 16, 19, 22, 24],
}
