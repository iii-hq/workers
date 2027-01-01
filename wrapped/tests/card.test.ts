import assert from 'node:assert/strict'
import { before, test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'
import { buildHistory, type Chat } from '../src/history.ts'
import { buildReport } from '../src/report/report.ts'
import type { Report } from '../src/report/types.ts'
import { yearBounds } from '../src/year.ts'
import { answered, at, chat, HOUR, madeUpYear, typed } from './made-up.ts'

/** The page is built for a browser, so its parts are bundled for Node here. React draws none of them. */
async function load(entry: string) {
  const { outputFiles } = await build({
    entryPoints: [fileURLToPath(new URL(`../ui/src/story/${entry}`, import.meta.url))],
    bundle: true,
    write: false,
    format: 'esm',
    plugins: [
      {
        name: 'no-react',
        setup(builder) {
          builder.onResolve({ filter: /^react/ }, ({ path }) => ({ path, namespace: 'no-react' }))
          builder.onLoad({ filter: /.*/, namespace: 'no-react' }, () => ({ contents: 'module.exports = {}' }))
        },
      },
    ],
    jsx: 'automatic',
  })
  return import(`data:text/javascript;base64,${Buffer.from(outputFiles[0]!.contents).toString('base64')}`)
}

const report = (chats: Chat[]): Report => {
  const { from, until } = yearBounds(2026, 'UTC')
  return buildReport(buildHistory(chats, from, until), 2026, 'UTC')
}

let slidesOf: (report: Report) => string[]
let buildShareCard: (...args: unknown[]) => { prims: { k: string; s?: string }[] }
let shareCopyOf: (report: Report, locale: string) => unknown
let laps: {
  layLaps: (workday: { threads: { hours: number }[] }) => { lap: number }[]
  lapsOf: (parts: unknown) => number
}
let stage: {
  metrics: (w: number, h: number) => { w: number; h: number }
  finaleLayout: (vp: unknown) => { cw: number; ch: number; cy: number; bar: boolean; gridEdge: number }
  TOUCH: number
  MIN_GRID_WIDTH: number
}
before(async () => {
  ;[{ slidesOf }, { buildShareCard }, { shareCopyOf }, laps, stage] = await Promise.all([
    load('looks.ts'),
    load('shareCard.ts'),
    load('shareCopy.ts'),
    load('laps.ts'),
    load('stage.ts'),
  ])
})

test('a full year plays every slide, and a short one only those with something to say', () => {
  assert.deepEqual(slidesOf(report(madeUpYear(2026))), [
    'start',
    'families',
    'mainModel',
    'spend',
    'handoffs',
    'hours',
    'promptsPerDay',
    'away',
    'longestThread',
    'workday',
    'title',
    'finale',
  ])
  const start = at('2026-05-04T08:00:00Z')
  const short = chat(
    'a',
    Array.from({ length: 21 }, (_, n) => [typed(start + (n * HOUR) / 4), answered(start + (n * HOUR) / 4 + 9)]).flat(),
  )
  assert.deepEqual(slidesOf(report([short])), ['start', 'title', 'finale'])
})

test('the card has no money and no chat on it', () => {
  const chats = madeUpYear(2026)
  const titles = [...new Set(chats.map(({ session }) => session.title!))]
  assert.ok(titles.length > 3)
  const counted = report(chats)
  // As if the report carried what the page knows about its chats.
  const full = { ...counted, longestThread: { ...counted.longestThread!, title: titles[0] }, titles }
  const { totalUsd, restUsd, peakDay, models } = counted.spend!
  const amounts = [totalUsd, restUsd, peakDay!.usd, ...models.map(({ usd }) => usd)].flatMap((usd) => [
    Math.floor(usd),
    Math.ceil(usd),
  ])
  for (const layout of ['land', 'port'])
    for (const frame of ['dark', 'light']) {
      const written = buildShareCard(full, layout, frame, shareCopyOf(full, 'en-US')).prims.flatMap(({ s }) =>
        s === undefined ? [] : [s],
      )
      assert.ok(written.includes('My main model') && written.includes('Wrapped 2026'))
      for (const secret of ['$', 'USD', 'made-up', ...titles])
        assert.ok(!written.some((words) => words.includes(secret)), `${secret} is on the card`)
      const numbers = written
        .flatMap((words) => words.match(/\d[\d,]*/g) ?? [])
        .map((n) => Number(n.replaceAll(',', '')))
      for (const amount of amounts) assert.ok(!numbers.includes(amount), `${amount} is on the card`)
    }
})

test('the card says no agent was at work when none was seen', () => {
  const start = at('2026-05-04T08:00:00Z')
  const unanswered = report([
    chat(
      'a',
      Array.from({ length: 21 }, (_, n) => typed(start + (n * HOUR) / 4)),
    ),
  ])
  assert.equal(unanswered.peakAgents, 0)
  const written = buildShareCard(unanswered, 'land', 'dark', shareCopyOf(unanswered, 'en-US')).prims.map(({ s }) => s)
  assert.equal(written[written.indexOf('agents at once') - 1], '0')
})

test('48 chats of an hour are two laps, and a minute more begins a third', () => {
  const hours = (count: number, rest: number[] = []) =>
    laps.layLaps({ threads: [...Array.from({ length: count }, () => 1), ...rest].map((n) => ({ hours: n })) })
  assert.equal(laps.lapsOf(hours(48)), 2)
  assert.equal(hours(48).at(-1)?.lap, 1)
  assert.equal(hours(48, [1 / 60]).at(-1)?.lap, 2)
})

test('the controls below the card stay in the pane, however small it is', () => {
  for (const [w, h] of [
    [300, 320],
    [320, 480],
    [390, 844],
    [700, 300],
    [700, 200],
    [1100, 640],
  ] as const) {
    const { cw, ch, cy, bar, gridEdge } = stage.finaleLayout(stage.metrics(w, h))
    assert.ok(cw > 0)
    assert.ok(bar || w - 2 * gridEdge >= stage.MIN_GRID_WIDTH)
    // Two rows of them, or one beside each other in a wide pane.
    const rows = bar ? stage.TOUCH : 2 * stage.TOUCH + 8
    assert.ok(cy + ch + 10 + rows <= h, `${w} × ${h}: ${cy + ch + 10 + rows}`)
  }
})
