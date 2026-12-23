/** Demo memories, those of the boards: what a shop's agent knows of Ana, of two repositories and of the reviewer. */
import { DAY, HOUR } from '../src/model/time'

export type Json = Record<string, unknown>

/** Friday 18 December 2026, 14:26 in São Paulo. */
export const SAO_PAULO = 'America/Sao_Paulo'
const OFFSET = -3 * HOUR
export const at = (month: number, day: number, hour = 0, minute = 0): number =>
  Date.UTC(2026, month - 1, day, hour, minute) - OFFSET
export const NOW = at(12, 18, 14, 26)
/** `12-18 14:05` */
export const when = (text: string): number => {
  const [month, day, hour, minute] = text.split(/[- :]/).map(Number)
  return at(month, day, hour, minute)
}

export const clockOf = (now = NOW): Json => ({
  timezone: SAO_PAULO,
  now,
  offsets: [{ from: 0, seconds: OFFSET / 1000 }],
})

export const YOU = 'main'
export const SHOP = 'shop-a1b2c3'
export const SITE = 'site-d4e5f6'
export const REVIEWER = 'agent-reviewer'
const BANK = { you: YOU, shop: SHOP, site: SITE, rev: REVIEWER }

export const BANKS: Json[] = [
  { name: YOU, description: '' },
  { name: SHOP, description: 'acme/shop' },
  { name: SITE, description: 'acme/site' },
  { name: REVIEWER, description: '' },
]

/** The rules as they are on disk, a file each. */
export const RULES: Record<string, Json[]> = {
  [YOU]: [
    {
      name: 'writing',
      content: '- Never use em-dashes.\n- Answer first, detail after.\n- Say “I don’t know” when you don’t.\n',
      updated_at: 0,
    },
  ],
  [SHOP]: [
    {
      name: 'care',
      content: '- Never bump a version by hand in this repository.\n- Ask before you touch the database.\n',
      updated_at: 0,
    },
  ],
}

type Row = [
  id: string,
  place: keyof typeof BANK,
  about: string,
  text: string,
  said: number,
  first: string,
  last: string,
  by: 'chat' | 'agent',
  title: string,
  quote: string,
  more: { pin?: 1; end?: string; was?: [string, string][] },
]

// biome-ignore format: one memory a line
const ROWS: Row[] = [
  ['y1','you','reviews','Ana wants small pull requests, one idea each.',6,'11-03 10:12','12-18 09:12','chat','PR digest','Keep them small. One idea in each, like I always say.',{pin:1}],
  ['y2','you','writing','Ana reads on her phone and wants the answer in the first line.',5,'11-05 08:41','12-16 08:33','chat','Release 2.4','I’m on my phone, put the answer first.',{}],
  ['y7','you','reviews','Ana likes a plan in three lines before any code is written.',4,'11-10 09:30','12-15 10:04','chat','Checkout with gift cards','Three lines first, then we talk about code.',{}],
  ['y3','you','calendar','Ana lives in São Paulo and works from 08:30 to 17:00.',3,'11-03 10:20','12-09 16:58','chat','Release 2.4','I stop at five, São Paulo time.',{}],
  ['y6','you','tools','Ana prefers pnpm and never runs npm in a repository.',3,'11-06 14:02','12-09 11:15','chat','Fix the stock sync','pnpm, please. Never npm.',{}],
  ['y13','you','calendar','Ana does not take meetings on Friday afternoons.',2,'12-11 15:10','12-18 08:50','chat','Release 2.4','Not on a Friday afternoon, that’s my quiet time.',{}],
  ['y4','you','calendar','Ana is away from 24 December to 4 January.',1,'12-18 14:05','12-18 14:05','chat','Release 2.4','I’m away from the 24th until 4 January, so let’s ship before that.',{}],
  ['y8','you','reviews','Ana tries every change on her own phone before she approves it.',2,'12-16 17:21','12-17 12:02','chat','New product page','Let me try it on my phone first, then I’ll approve.',{}],
  ['y12','you','writing','Ana writes to Leo in Portuguese and to Mira in English.',2,'12-08 10:45','12-14 09:31','chat','PR digest','To Leo in Portuguese, to Mira in English.',{}],
  ['y14','you','writing','Ana wants to hear the bad news first.',2,'12-07 13:40','12-10 18:05','chat','Fix the stock sync','Bad news first, always.',{}],
  ['y5','you','home','Ana picks her son up from school on Wednesdays at 16:30.',2,'11-18 11:20','12-02 10:09','chat','Release 2.4','Can’t on Wednesday, that’s the school run, half past four.',{}],
  ['y9','you','writing','Ana learns best from an example first, and the rule after it.',2,'11-12 16:44','11-28 10:30','chat','Learning Rust','Show me an example, then tell me the rule.',{}],
  ['y11','you','home','Ana’s son is called Tomás. He turns seven on 9 February.',1,'12-02 10:11','12-02 10:11','chat','Release 2.4','Tomás turns seven on 9 February, I want that day free.',{}],
  ['y15','you','tools','Ana is learning Rust and likes a short why beside new syntax.',1,'12-17 18:22','12-17 18:22','chat','Learning Rust','I’m still learning, tell me why when it’s new.',{}],
  ['y10','you','home','Ana is allergic to peanuts.',1,'11-21 12:03','11-21 12:03','chat','Team lunch','Order for eight, and no peanuts, I’m allergic.',{}],
  ['s1','shop','warehouse-api','warehouse-api is slow around noon on Fridays.',3,'12-18 11:52','12-18 11:52','chat','Fix the stock sync','It’s the warehouse again. They are always slow around noon on Fridays.',{was:[['27 Nov','warehouse-api is slow at noon.'],['6 Nov','The warehouse is slow at lunch time.']]}],
  ['s5','shop','billing','Leo owns billing. Ask him about invoices.',4,'11-04 15:33','12-14 15:20','chat','PR digest','Invoices? That’s Leo. Billing is his.',{}],
  ['s4','shop','inventory','The stock sync always retries three times.',1,'12-18 10:31','12-18 10:31','chat','Fix the stock sync','Keep it at three retries for this release.',{}],
  ['s3','shop','warehouse-api','The warehouse portal has no API. Check it in a browser.',1,'12-18 13:40','12-18 13:40','agent','Fix the stock sync','',{}],
  ['s10','shop','backup','Postgres is backed up every 6 hours.',1,'12-18 13:20','12-18 13:20','agent','Fix the stock sync','',{}],
  ['s6','shop','releases','Release 2.4 waits for #482.',1,'12-18 09:40','12-18 09:40','chat','Release 2.4','2.4 goes out when #482 is in.',{end:'12-25'}],
  ['s7','shop','releases','Releases leave on Fridays, before 16:00.',3,'11-13 09:15','12-15 11:02','chat','Release 2.4','Friday, before four. After that we freeze.',{}],
  ['s11','shop','checkout','Mira reviews anything that touches checkout.',3,'11-11 10:50','12-16 16:12','chat','Checkout with gift cards','If it touches checkout, Mira looks at it.',{}],
  ['s2','shop','inventory','The stock sync runs every 15 minutes and gives up after 30 seconds.',2,'11-10 09:55','12-18 10:31','chat','Fix the stock sync','Every 15 minutes, and it gives up after 30 seconds.',{}],
  ['s12','shop','checkout','Never try checkout with a real card. Use the ones in docs/test-cards.md.',2,'12-08 14:26','12-15 10:40','chat','Checkout with gift cards','Not with a real card! They’re in docs/test-cards.md.',{}],
  ['s15','shop','checkout','Prices are stored in cents, never as decimals.',2,'12-08 15:01','12-15 10:48','chat','Checkout with gift cards','Cents, always cents.',{was:[['12 Nov','Prices are stored as decimals.']]}],
  ['s13','shop','releases','The release goes out on Friday before four.',1,'12-15 11:04','12-15 11:04','chat','Release 2.4','It goes out on Friday before four.',{}],
  ['s14','shop','mailer','mailer opens a connection for each email, so a burst can be refused.',1,'12-17 15:37','12-17 15:37','agent','PR digest','',{}],
  ['s20','shop','inventory','A returned item counts as stock only after the warehouse checks it.',1,'12-17 10:26','12-17 10:26','chat','Checkout with gift cards','It’s not stock again until the warehouse has checked it.',{}],
  ['s17','shop','leo','Leo is on call this week.',1,'12-14 09:32','12-14 09:32','chat','PR digest','Leo is on call this week.',{end:'12-21'}],
  ['s22','shop','mira','Mira is at the trade fair until Monday.',1,'12-17 17:05','12-17 17:05','chat','Release 2.4','Mira is at the fair until Monday, don’t wait for her.',{end:'12-24'}],
  ['s8','shop','releases','#471 needs a second review from Mira.',1,'12-13 19:48','12-13 19:48','chat','PR digest','471 still needs Mira.',{end:'12-20'}],
  ['s9','shop','backup','Postgres is backed up at 03:00.',1,'11-02 09:20','11-02 09:20','chat','First day in the shop','The backup runs at 03:00, stay off the database then.',{}],
  ['s16','shop','staging','The staging shop is at staging.acme.test.',2,'11-05 13:12','11-24 17:40','chat','New product page','It’s on staging.acme.test.',{}],
  ['s18','shop','warehouse','The label printer jams when the day passes 200 orders.',1,'11-24 18:02','11-24 18:02','chat','Fix the stock sync','Over 200 orders in a day and the label printer jams.',{}],
  ['s19','shop','releases','#466 broke the label printer.',1,'12-09 12:14','12-09 12:14','chat','PR digest','It was 466 that broke the label printer.',{end:'12-16'}],
  ['s21','shop','thumbnails','Thumbnails are made in three sizes: 200, 600 and 1200.',1,'11-30 11:36','11-30 11:36','agent','New product page','',{}],
  ['t2','site','photos','Product photos are never cropped on the site.',3,'11-20 10:05','12-10 14:44','chat','New product page','Don’t crop the photos. Ever.',{}],
  ['t3','site','mira','Mira writes the texts of the site. Do not rewrite them.',2,'11-25 15:18','12-03 09:22','chat','New product page','Those are Mira’s words, leave them.',{}],
  ['t1','site','deploys','The site is built with Astro and goes live on merge.',2,'12-10 10:31','12-16 10:02','chat','New product page','It goes live when you merge.',{was:[['18 Nov','The site is deployed by hand on Thursdays.']]}],
  ['t4','site','speed','The site must open in under two seconds on a phone.',2,'12-07 11:08','12-16 10:15','chat','New product page','Two seconds on a phone, no more.',{}],
  ['t6','site','photos','#479 is on hold until the new photos arrive.',1,'12-16 11:30','12-16 11:30','chat','New product page','Hold 479 until the photos are here.',{end:'12-23'}],
  ['t5','site','deploys','The Christmas page comes down on 6 January.',1,'12-16 10:20','12-16 10:20','chat','New product page','Take the Christmas page down on the 6th.',{}],
  ['r2','rev','pictures','Mira wants a picture of every change people can see.',2,'12-14 16:40','12-16 16:14','chat','PR digest','Tell the reviewer: no picture, no approval. Mira asked.',{}],
  ['r1','rev','tests','A missing comment may pass, a missing test may not.',2,'12-11 11:20','12-15 10:52','chat','PR digest','Tell the reviewer to let comments go, never tests.',{}],
  ['r3','rev','size','A pull request over 400 lines goes back to be split.',1,'12-15 16:30','12-15 16:30','chat','PR digest','Over 400 lines? Send it back.',{}],
]

/** What is not told any more: [id, place, text, when it left, what took its place, when it was learnt]. */
// biome-ignore format: one memory a line
const LEFT: [string, keyof typeof BANK, string, string, string, string][] = [
  ['x1','shop','warehouse-api is slow at noon.','12-18 11:52','s1','11-27'],
  ['x3','you','Ana wants the pull request digest at 08:00.','12-18 09:20','','11-19'],
  ['x8','shop','#458 waits for new photos.','12-17 02:00','','11-17'],
  ['x4','shop','The freeze starts at 17:00.','12-15 11:02','s7','11-13'],
  ['x5','shop','Leo is away until 11 December.','12-14 08:58','','12-03'],
  ['x7','site','The site is deployed by hand on Thursdays.','12-10 10:31','t1','11-18'],
  ['x6','shop','Prices are stored as decimals.','12-08 15:01','s15','11-12'],
  ['x2','shop','The warehouse is slow at lunch time.','11-27 12:31','x1','11-06'],
]

const session = (title: string) => `chat-${title.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`
export const TITLES: Record<string, string> = Object.fromEntries(ROWS.map(([, , , , , , , , t]) => [session(t), t]))
/** What the person said for a memory to be kept. */
export const QUOTES: Record<string, string> = Object.fromEntries(ROWS.map((r) => [r[0], r[9]]))

/** One memory as the worker answers it. */
export const memoryOf = (id: string, text: string, more: Json = {}): Json => ({
  id,
  text,
  entities: ['user'],
  tags: [],
  confidence: 'extracted',
  source: {},
  corroboration: 0,
  pinned: false,
  created_at: NOW,
  updated_at: NOW,
  stated_at: NOW,
  revision: 1,
  ...more,
})

/** The banks as the worker holds them, at `NOW`. */
export function records(): Record<string, Json[]> {
  const banks: Record<string, Json[]> = { [YOU]: [], [SHOP]: [], [SITE]: [], [REVIEWER]: [] }
  for (const [id, place, about, text, said, first, last, by, title, , more] of ROWS) {
    banks[BANK[place]].push(
      memoryOf(id, text, {
        entities: place === 'you' ? [about, 'user'] : [about],
        tags: more.end && !/#\d/.test(text) ? ['transient'] : [],
        confidence: by === 'agent' ? 'stated' : 'extracted',
        source: { session_id: session(title), ...(by === 'agent' ? { turn_id: 'turn' } : {}) },
        corroboration: said - 1,
        pinned: more.pin === 1,
        created_at: when(first),
        updated_at: when(last),
        stated_at: when(last),
        revision: said,
      }),
    )
  }
  for (const [id, place, text, left, into, first] of LEFT) {
    banks[BANK[place]].push(
      memoryOf(id, text, {
        source: { session_id: session('Fix the stock sync') },
        created_at: when(`${first} 10:00`),
        updated_at: when(left),
        stated_at: when(`${first} 10:00`),
        invalid_at: when(left),
        ...(into ? { superseded_by: into } : {}),
        revision: 2,
      }),
    )
  }
  return banks
}

/** What was done to them, but for `learnt` and `said`: who, by id. */
export const BY: Record<string, string> = { x8: 'nightly', x3: 'you', x5: 'you' }

export { DAY }

/** One of them, by its id. */
export const record = (id: string): Json =>
  Object.values(records())
    .flat()
    .find((m) => m.id === id) ?? {}
