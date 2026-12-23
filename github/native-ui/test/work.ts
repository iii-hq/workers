/**
 * How much the script works in one step. On a device a step past 250 ms of
 * wall time ends the whole app. A busy machine makes that time long by
 * itself, so here it is only the last net (NET, in fake.ts), and what is
 * looked at is what the script does: how much it draws, and the processor's
 * time its longest step takes, at best of eight. With four processes to a
 * core the same step took from 0.66 to 1.15 of the limit: one round, or
 * three, now and then says more than it.
 */
import { appendFileSync } from 'node:fs'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect } from 'vitest'
import type { Json } from './fake'

/** The longest a step may take of the processor here: a phone takes three times as long. */
export const MOST_MS = 60
/** What `slower` measures where MOST_MS was set. */
const REFERENCE_MS = 2.5
/** The most that one step may add to a page. */
export const MOST = { nodes: 700, chars: 90_000 } as const

const now = (): number => {
  const { user, system } = process.threadCpuUsage?.() ?? process.cpuUsage()
  return (user + system) / 1000
}

/** What a fixed piece of work takes of the processor here and now, against the machine the limit was measured on. */
function slower(): number {
  let best = Number.POSITIVE_INFINITY
  for (let round = 0; round < 5; round++) {
    const start = now()
    let n = 0
    for (let i = 0; i < 60_000; i++) n += /(\d+)-(\w)/.exec(`${i}-a`)?.[1].length ?? 0
    best = Math.min(best, now() - start + (n ? 0 : 1))
  }
  return Math.max(1, best / REFERENCE_MS)
}

/** The longest step since it was last asked, in ms of this thread. */
export function watch(host: TestHost): () => number {
  let longest = 0
  const inner = host as unknown as { _budget(ms: number, where: string, go: () => unknown): unknown }
  const budget = inner._budget
  inner._budget = function (ms, where, go) {
    const start = now()
    try {
      return budget.call(this, ms, where, go)
    } finally {
      if (where !== 'load') longest = Math.max(longest, now() - start)
    }
  }
  return () => {
    const was = longest
    longest = 0
    return was
  }
}

/** What stands on the page: its nodes, and the characters in them. */
export function size(host: TestHost, page?: number): { nodes: number; chars: number } {
  let [nodes, chars] = [0, 0]
  const weigh = (v: unknown): void => {
    if (typeof v === 'string') chars += v.length
    else if (v && typeof v === 'object') for (const x of Object.values(v)) weigh(x)
  }
  const walk = (node: Json): void => {
    nodes++
    weigh(node.props)
    for (const list of Object.values(node.slots ?? {})) for (const child of list as Json[]) walk(child)
  }
  walk(host.tree(page) as Json)
  return { nodes, chars }
}

export type Step = [name: string, go: (host: TestHost) => Promise<unknown>]
/** Opens a page and goes through `steps`; none of them is too much for one step of the script. */
export async function look(name: string, open: () => Promise<TestHost>, steps: Step[] = []): Promise<void> {
  const best: number[] = []
  const held: string[] = []
  let most = 0
  // As soon as one is under the limit it is enough.
  for (let round = 0; round < (process.env.MEASURE ? 3 : 8); round++) {
    const host = await open()
    // `open` has made the host only: what it draws is a step too.
    const took = watch(host)
    let i = 0
    let was = { nodes: 0, chars: 0 }
    for (const [what, go] of steps) {
      await go(host)
      await host.settle()
      best[i] = Math.min(best[i] ?? Number.POSITIVE_INFINITY, took())
      const is = size(host, [...host.roots.keys()].at(-1))
      held[i++] = `${what}: ${is.nodes} nodes, ${is.chars} characters`
      if (!process.env.MEASURE) expect(is.nodes - was.nodes, `${name}, ${held[i - 1]}`).toBeLessThanOrEqual(MOST.nodes)
      if (!process.env.MEASURE) expect(is.chars - was.chars, `${name}, ${held[i - 1]}`).toBeLessThanOrEqual(MOST.chars)
      was = is
    }
    expect([host.exceptions, host.violations, host.failed]).toEqual([[], [], null])
    host.dispose()
    most = Math.max(most, MOST_MS * slower())
    if (Math.max(...best) <= most && !process.env.MEASURE) break
  }
  if (process.env.MEASURE)
    appendFileSync(
      process.env.MEASURE,
      held.map((h, i) => `${((best[i] * MOST_MS) / most).toFixed(0)} ms ${name}, ${h}\n`).join(''),
    )
  else
    expect(
      Math.max(...best),
      `${name}: ${best.map((ms, i) => `${steps[i][0]} ${ms.toFixed(0)} ms`).join(', ')}`,
    ).toBeLessThanOrEqual(most)
}
/** Presses `tag` for as long as it is there: `n` times at most. */
export const pressAll = (tag: string, n = 8): Step[] =>
  Array.from({ length: n }, (_, i) => [
    `${tag} ${i + 1}`,
    async (host) => {
      const [button] = host.findAll(tag).filter((b) => b.props?.visible !== false)
      if (button) await host.press(button.id)
    },
  ])
