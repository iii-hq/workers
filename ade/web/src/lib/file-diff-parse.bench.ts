import { preloadDiffHTML } from '@pierre/diffs/ssr'
import { bench, describe } from 'vitest'
import { parseFileDiff } from './file-diff-parse'
import { FILE_DIFF_THEME } from './file-diff-theme'

/**
 * The files that stood still before the limits in `file-diff-parse.ts`. A case
 * over its budget fails. By hand, with `pnpm bench` in `ade/web`: budgets are
 * in processor time, so that a busy machine doesn't count, and leave a slow
 * one room. Without the limits these take many times as long, or minutes. No
 * warmup: what it throws is lost.
 */
const lines = (count: number, line: (index: number) => string) =>
  Array.from({ length: count }, (_, index) => line(index)).join('')
const code = (index: number) =>
  index % 5 === 4 ? '}\n' : `  const value${index} = ${index}\n`
const indented = (index: number) => `  ${code(index)}`
const plain = lines(20_000, code)

const compare = (before: string, after: string) =>
  parseFileDiff(
    { name: 'a.ts', contents: before },
    { name: 'a.ts', contents: after },
    false,
  )

/** Drawn whole, with its words and colours, as `ui/FileDiff` asks for it. */
async function draw(before: string, after: string) {
  const { fileDiff, simplified, tokenizeMaxLineLength } = compare(before, after)
  await preloadDiffHTML({
    fileDiff,
    options: {
      theme: FILE_DIFF_THEME,
      lineDiffType: simplified ? 'none' : 'word-alt',
      tokenizeMaxLineLength,
    },
  })
}

const within = (budgetMs: number, name: string, run: () => unknown) =>
  bench(
    `${name}, at most ${budgetMs} ms`,
    async () => {
      const start = process.cpuUsage()
      await run()
      const { user, system } = process.cpuUsage(start)
      const took = Math.round((user + system) / 1000)
      if (process.env.BENCH_SAY) console.log(name, took)
      if (took > budgetMs) throw new Error(`${name} took ${took} ms`)
    },
    { iterations: 3, time: 0, warmupIterations: 0, warmupTime: 0 },
  )

describe('comparing 20,000 lines', () => {
  within(1_000, 'indented anew', () => compare(plain, lines(20_000, indented)))
  within(1_000, 'rewritten', () =>
    compare(
      plain,
      lines(20_000, (index) => `  let other${index} = '${index}'\n`),
    ),
  )
  within(3_000, 'in another order', () =>
    compare(
      plain,
      lines(20_000, (index) => code(19_999 - index)),
    ),
  )
})

describe('comparing and drawing', () => {
  const short = lines(3_000, code)
  const wide = (mark: string) =>
    lines(400, (index) => `const row${index} = [${`${mark},`.repeat(485)}]\n`)
  within(3_000, '3,000 lines indented anew', () =>
    draw(short, lines(3_000, indented)),
  )
  within(3_000, '400 lines of 990 characters', () => draw(wide('1'), wide('2')))
})
