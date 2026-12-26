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
before(async () => {
  ;[{ slidesOf }, { buildShareCard }] = await Promise.all([load('looks.ts'), load('shareCard.ts')])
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
  const words = new Proxy(
    { locale: 'en-US' },
    { get: (known, key) => (key === 'locale' ? known.locale : `<${String(key)}>`) },
  )
  const full = report(madeUpYear(2026))
  for (const layout of ['land', 'port'])
    for (const frame of ['dark', 'light']) {
      const written = buildShareCard(full, layout, frame, words)
        .prims.flatMap(({ s }) => (s === undefined ? [] : [s]))
        .join('\n')
      assert.match(written, /Opus 5/)
      assert.doesNotMatch(written, /\$|made-up|checkout|search page|spend/i)
    }
})
