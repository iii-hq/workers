// The corners and the guide's examples in the SDK's test host, as Babel builds
// them and as the worker does, with the SDK it puts in front: the app gets the
// very same messages from both.
import { globSync, readFileSync } from 'node:fs'
import { basename, join } from 'node:path'
import { build } from '../../native-ui/test/build.mjs'
import { compile, createTestHost, finish, repository } from './kit.mjs'

const SDK = readFileSync(join(repository, 'crates/widget-compiler/native-ui/dist/sdk.js'), 'utf8')
const TITLE = 'A "widget"'
const TEXT = 'What is in “it”'
/** What the app mounts a widget with, in a conversation. */
const CALL = { fn: 'widget::call', input: {}, output: null, state: 'done' }
const ANSWERS = {
  // Nothing was pushed yet.
  'widget::data': null,
  'photos::progress': { moved: 1240, total: 4900, paused: false },
  'photos::pause': { moved: 1250, total: 4900, paused: true },
  'orders::by-day': { days: ['Mon', 'Tue'], orders: [120, 980], best: [{ name: 'Mug', orders: 40 }] },
  'shop::sale': {
    sold: 1946,
    hoped: 2400,
    days: [
      { name: 'Fri', sold: 392 },
      { name: 'Sat', sold: 371 },
    ],
    steps: [
      { name: 'Cart', people: 3910 },
      { name: 'Paid', people: 1946 },
    ],
  },
}
const answer = ({ fn }) =>
  fn in ANSWERS ? { outcome: 'done', value: ANSWERS[fn] } : { outcome: 'refused', code: 'not_listed', message: 'no' }

const pushed = (at_ms, data) => ({ event: { at_ms, state: 'running', progress: { done: at_ms, all: 40 }, data } })

/** What a person does with each, or an agent. */
const touches = {
  corner: async (host) => {
    for (let times = 0; times < 3; times++) await host.press('go')
  },
  'photos.tsx': async (host) => {
    await host.press({ type: 'Button', text: 'Pause' })
    await host.emitObserved('widget::feed', { event: { moved: 4900, total: 4900, paused: false } })
  },
  'seats.tsx': async (host) => {
    await host.slide({ type: 'Slider' }, [40, 61])
    await host.select({ type: 'Segmented' }, 0)
  },
  'orders.tsx': async (host) => {
    await host.select({ type: 'Segmented' }, 2)
  },
  'sale.tsx': async (host) => {
    await host.mount('root', { place: 'page' })
    await host.select({ type: 'Chart', labels: ['Fri', 'Sat'] }, 1)
    await host.emitObserved('widget::feed', { event: { ...ANSWERS['shop::sale'], sold: 1950 } })
  },
  'decisions.tsx': async (host) => {
    const first = { what: 'Returns within 30 days', why: 'Most come back in two weeks' }
    const more = { what: 'A refund in two days', why: 'The bank takes one' }
    await host.emitObserved('widget::feed', pushed(1, { decided: [first], open: ['Who pays for the parcel'] }))
    await host.emitObserved('widget::feed', pushed(2, { decided: [first, more], open: [] }))
  },
  'discount.tsx': async (host) => {
    await host.slide({ type: 'Slider' }, [25])
    await host.select({ type: 'Segmented' }, 2)
  },
  'progress.tsx': async (host) => {
    await host.emitObserved('widget::feed', pushed(1, { p95: [340] }))
    await host.emitObserved('widget::feed', pushed(2, { p95: [340, 212] }))
  },
}

async function drawn(bundle, touch) {
  const host = await createTestHost({ bundle, ns: 'widget', calls: { 'widget::call': answer } })
  await host.mountMessage('main', [CALL], { w: 340 })
  await touch(host)
  await host.mount('root', { place: 'page', width: 700 })
  await host.mountWidget('main', {}, { size: 'M', w: 358, h: 160 })
  host.dispose()
  return host.messages
}

const wrong = []
const files = globSync(join(repository, 'crates/widget-compiler/{tests/corners,native-ui/examples}/*.tsx'))
let messages = 0
for (const file of files) {
  const name = basename(file)
  const touch = touches[name] ?? touches.corner
  try {
    const { calls, observes } = lists(readFileSync(file, 'utf8'))
    const options = { title: TITLE, text: TEXT, calls, observes }
    const theirs = await drawn(await build(file, TITLE, TEXT), touch)
    const ours = await drawn(SDK + compile(readFileSync(file, 'utf8'), options).code, touch)
    messages += ours.length
    const at = theirs.findIndex((message, index) => message !== ours[index])
    if (at >= 0 || theirs.length !== ours.length) wrong.push(`${name}\n  Babel: ${theirs[at]}\n  ours:  ${ours[at]}`)
  } catch (error) {
    wrong.push(`${name}: ${error.stack}`)
  }
}
if (files.length < 15) wrong.push(`only ${files.length} widgets found`)
finish(wrong, `${files.length} widgets, ${messages} messages, ${wrong.length} not the same`)

/** The functions a file names. */
function lists(source) {
  const named = (call) => [...new Set([...source.matchAll(call)].map(([, id]) => id))]
  return {
    calls: named(/(?:useCall|iii\.call)(?:<\w+>)?\('([^']+)'/g),
    observes: named(/(?:useObserve|iii\.on)(?:<\w+>)?\('([^']+)'/g),
  }
}
