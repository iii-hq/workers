/**
 * The playground without a key: runs whose model side was written in advance. Everything else happens as with a
 * key (the loop, the compiler, the app's first run, the mistakes it catches), so a run goes through the same
 * states. Each one's app is an example (examples/play-*.tsx); the drafts before it are made from it, by taking
 * back what the run is going to change.
 */

import { exampleById } from '@/lib/examples'
import { IDEAS } from '@/lib/ideas'

interface Edit {
  find: string
  replace: string
}

/** One reply of the written model. */
export interface WrittenReply {
  thinking?: string
  text?: string
  calls?: { fn: string; input: unknown }[]
}

export interface Run {
  id: string
  /** What is asked, and what the written model answers with, reply by reply. */
  asks: { ask: string; replies: WrittenReply[] }[]
}

/** `source` as it was before `edits`. */
export function before(source: string, edits: Edit[]): string {
  return [...edits].reverse().reduce((s, e) => {
    if (s.split(e.replace).length !== 2)
      throw new Error(`the run's edit is not in its app once: ${e.replace.slice(0, 80)}`)
    return s.replace(e.replace, () => e.find)
  }, source)
}

const write = (title: string, source: string) => ({ fn: 'app::write', input: { title, source } })
const edit = (edits: Edit[]) => ({ fn: 'app::edit', input: { edits } })
const read = (...names: string[]) => ({ fn: 'docs::read', input: { names } })
const askOf = (title: string) => IDEAS.find((i) => i.title === title)?.ask ?? title

function bakery(): Run {
  const app = exampleById('play-bakery')?.source ?? ''
  const money: Edit[] = [
    {
      find: `  const total = createMemo(() => breads().reduce((sum, b) => sum + b.sold, 0))
`,
      replace: `  const total = createMemo(() => breads().reduce((sum, b) => sum + b.sold, 0))
  const earned = createMemo(() => [...breads()].sort((a, b) => b.sold * b.price - a.sold * a.price))
`,
    },
    { find: `ids={['next', 'shelf', 'morning']}`, replace: `ids={['next', 'shelf', 'morning', 'money']}` },
    {
      find: `each: ['next', 'shelf', 'morning'], min`,
      replace: `each: ['next', 'shelf', 'morning', 'money'], min`,
    },
    { find: `tiles: ['shelf'] }`, replace: `tiles: ['shelf', 'money'] }` },
    {
      find: `          </Tiles>`,
      replace: `${app.slice(app.indexOf('            <Card gap={12}>\n              <Text role="strong">What it earned'), app.indexOf('          </Tiles>'))}          </Tiles>`,
    },
  ]
  const kind: Edit[] = [{ find: 'kind="filled" icon="flame"', replace: 'kind="primary" icon="flame"' }]
  const first = before(app, money)
  return {
    id: 'bakery',
    asks: [
      {
        ask: askOf('A bakery’s morning'),
        replies: [
          {
            thinking:
              'What matters at 9:40 in a bakery is what runs out next, so that goes first and largest, with the button right under it. The shelf below as meters, and the morning as bars.',
            text: 'I’ll put what runs out first at the top, with the oven one press away.',
            calls: [write('The bakery', before(first, kind))],
          },
          { text: 'A button has no “filled” kind here. Its name is “primary”.', calls: [edit(kind)] },
          {
            text: 'Your bakery is open. Press **Bake 24 more** and the croissants go in the oven; people keep buying while they bake.',
          },
        ],
      },
      {
        ask: 'Now show me what each one earned, best first.',
        replies: [
          {
            text: 'One more card, sorted by money and not by how many.',
            calls: [edit(money)],
          },
          {
            text: 'It’s in. Croissants sell the most, and still lose to the ones that cost more. Keep an eye on the order: it changes as they sell.',
          },
        ],
      },
    ],
  }
}

function tour(): Run {
  const app = exampleById('play-tour')?.source ?? ''
  const van: Edit[] = [
    { find: '  Scroll,\n  Spine,', replace: '  Scroll,\n  Slider,\n  Spine,' },
    { find: '  For,\n  iii,', replace: '  For,\n  Icon,\n  iii,' },
    {
      find: `
function Root() {`,
      replace: `/** Litres in a kilometre, with four people, a drum kit and a cat. */
const THIRST = 0.115

function Root() {`,
    },
  ]
  const fuel: Edit[] = [
    {
      find: `  const [picked, setPicked] = createSignal('Toulouse')
`,
      replace: `  const [picked, setPicked] = createSignal('Toulouse')
  const [fuel, setFuel] = createSignal(1.72)
`,
    },
    { find: `ids={['next', 'road', 'city', 'cities']}`, replace: `ids={['next', 'road', 'city', 'cities', 'van']}` },
    {
      find: `each: ['next', 'road', 'cities', 'city'], min`,
      replace: `each: ['next', 'road', 'cities', 'city', 'van'], min`,
    },
    { find: `tiles: ['city'] }`, replace: `tiles: ['city', 'van'] }` },
    {
      find: `          </Tiles>`,
      replace: `${app.slice(app.indexOf('            <Card gap={10}>\n              <Row gap={8}>\n                <Icon name="route"'), app.indexOf('          </Tiles>'))}          </Tiles>`,
    },
  ]
  const date: Edit[] = [
    {
      find: `const dateOf = (at: number) => new Intl.DateTimeFormat('en', { month: 'short', day: 'numeric' }).format(at)`,
      replace: `const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
const dateOf = (at: number) => \`\${MONTHS[new Date(at).getMonth()]} \${new Date(at).getDate()}\``,
    },
  ]
  const first = before(before(app, fuel), van)
  return {
    id: 'tour',
    asks: [
      {
        ask: askOf('The band’s tour'),
        replies: [
          {
            thinking:
              'Three questions: when do we play, how far are we, how is it selling. A Countdown, a Road and a Spine of the cities have exactly those shapes. I should check what Road and Spine take.',
            calls: [read('Road', 'Spine')],
          },
          {
            text: 'A countdown to tonight, the road to Turin, and a city at a time.',
            calls: [write('The tour', before(first, date))],
          },
          { text: 'There is no Intl on a device, so I’ll write the dates by hand.', calls: [edit(date)] },
          {
            text: 'Ready for the van. Toulouse is sold out: press it and add a second night, or pick Lyon, which needs the help.',
          },
        ],
      },
      {
        ask: 'Add what the van costs us in fuel, with the price to play with.',
        replies: [
          { text: 'A card with a slider for the price of a litre.', calls: [edit([...van, ...fuel])] },
          { text: 'It’s under the city. Drag the price and the whole tour’s fuel follows.' },
        ],
      },
    ],
  }
}

function aquarium(): Run {
  const app = exampleById('play-aquarium')?.source ?? ''
  const panel = app.slice(app.indexOf('          <StatusPanel'), app.indexOf('          <Tiles'))
  const memo = `  const hungry = createMemo(() => fish().filter((f) => Date.now() - f.fed > HUNGRY))\n`
  const warn: Edit[] = [
    { find: '  Slider,\n  Text,', replace: '  Slider,\n  StatusPanel,\n  Text,' },
    { find: '  Column,\n  createSignal,', replace: '  Column,\n  createMemo,\n  createSignal,' },
    { find: `  const feed = (names`, replace: `${memo}  const feed = (names` },
    { find: `          <Tiles`, replace: `${panel}          <Tiles` },
  ]
  return {
    id: 'aquarium',
    asks: [
      {
        ask: askOf('An aquarium'),
        replies: [
          {
            thinking:
              'Temperature and pH are values in a safe range, so gauges. The heater is an amount, so a slider, and the water should follow it slowly. I want to check the Gauge and the Slider before I write.',
            calls: [read('Gauge', 'Slider', 'Timestamp')],
          },
          {
            text: 'Two needles, a heater that moves one of them, and everybody’s last meal.',
            calls: [write('The aquarium', before(app, warn))],
          },
          {
            text: 'It’s alive. Turn the heater up and watch the needle go after it. Otis has been waiting for lunch, so press **Feed**.',
          },
        ],
      },
      {
        ask: 'Warn me when somebody hasn’t eaten for 8 hours.',
        replies: [
          { text: 'A notice at the top that leaves when they have eaten.', calls: [edit(warn)] },
          { text: 'It says who is hungry. Feed them and it goes away.' },
        ],
      },
    ],
  }
}

function chess(): Run {
  const app = exampleById('play-chess')?.source ?? ''
  const live: Edit[] = [
    { find: '  Icon,\n  Meter,\n  Page,', replace: '  Icon,\n  iii,\n  Meter,\n  onCleanup,\n  onMount,\n  Page,' },
    {
      find: `
function Root() {
  const [boards] = createSignal(BOARDS)`,
      replace: `${app.slice(app.indexOf('const NEXT ='), app.indexOf('\nfunction Root'))}
function Root() {
  const [boards, setBoards] = createSignal(BOARDS)`,
    },
    {
      find: `  const playing = createMemo(() => boards().filter((b) => !b.over).length)
`,
      replace: app.slice(app.indexOf('  const playing ='), app.indexOf('\n  const Side =')),
    },
  ]
  const html: Edit[] = [
    {
      find: `<div>
                    A striped one is being played. Press one to watch it.
                  </div>`.replaceAll('                  ', '              '),
      replace: `<Text role="small" tone="muted">
                A striped one is being played. Press one to watch it.
              </Text>`,
    },
  ]
  return {
    id: 'chess',
    asks: [
      {
        ask: askOf('The chess club'),
        replies: [
          {
            thinking:
              'A square per board is a Blocks with size square: striped while it is played, full when it is over. Picking one opens the game. The table and the rating of whoever is picked go beside it.',
            text: 'A square for each board, and the game on the one you press.',
            calls: [write('Chess club', before(before(app, live), html))],
          },
          { text: 'A habit from the web: there is no div here. That line is a Text.', calls: [edit(html)] },
          {
            text: 'Round six is on. Press a square to watch its game, and a name in the table for the season behind it.',
          },
        ],
      },
      {
        ask: 'Let the evening go on: make them move.',
        replies: [
          { text: 'A move every second and a half, until somebody wins.', calls: [edit(live)] },
          { text: 'They’re playing. When the bar goes to one side the game ends and its square fills up.' },
        ],
      },
    ],
  }
}

/** By the title of the idea it answers. */
export const RUNS: Record<string, () => Run> = {
  'A bakery’s morning': bakery,
  'The band’s tour': tour,
  'An aquarium': aquarium,
  'The chess club': chess,
}

export function runFor(ask: string): Run | null {
  const idea = IDEAS.find((i) => i.ask === ask.trim())
  return idea ? (RUNS[idea.title]?.() ?? null) : null
}
