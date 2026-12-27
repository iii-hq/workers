/** What is drawn with a letter: the one measure a phone needs reaches each of them, and each has its words. */
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { begun, ENV, giveBegin, put, sendFirst } from './begin'
import { farm, giveComputers } from './computers'
import { app, DESK, PHONE, TURNED, type Worker, worker } from './fake'
import { inside } from './inside'
import { giveUp, rising } from './up'
import { type Json, world } from './world'

type Node = ReturnType<TestHost['find']>
interface Letter {
  text: string
  size: number | undefined
  over: number
  row: number | null
  words: string | undefined
}
const DRAWS = /[█▃]/
let host: TestHost
afterEach(() => host?.dispose())

/** Every letter that is a drawing, the lowest height set around it, and the words it stands in. */
function letters(): Letter[] {
  const out: Letter[] = []
  const walk = (node: Node, row: number | null, words: string | undefined) => {
    if (!node || node.props?.visible === false) return
    const p = node.props ?? {}
    const said = words ?? (p.a11yLabel as string | undefined)
    if (typeof p.text === 'string' && DRAWS.test(p.text))
      out.push({ text: p.text, size: p.size as number, over: (p.padding as number[])?.[0] ?? 0, row, words: said })
    const h = typeof p.height === 'number' && p.height > 0 ? p.height : row
    for (const kids of Object.values(node.slots ?? {})) for (const kid of kids as Node[]) walk(kid, h, said)
  }
  walk(host.tree() as Node, null, undefined)
  return out
}

const PAGES: Record<string, () => [string, Json, Worker]> = {
  up: () => ['up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' }, giveUp(worker(rising()), inside())],
  computers: () => ['computers', {}, giveComputers(worker(world()), farm())],
  'the first version': () => {
    const w = giveBegin(worker(world()), begun({ up: new Set(['points', 'http']) }))
    put(w.cloud)
    sendFirst(w.cloud)
    return ['env', { id: ENV }, w]
  },
  deploys: () => ['env', { id: 'shop-prod', tab: 'deploys' }, worker(world())],
  'one on its way': () => ['deploy', { env: 'shop-prod', id: 'dep-shop-prod-214' }, worker(world())],
  versions: () => ['versions', {}, worker(world())],
  now: () => ['env', { id: 'cour-prod' }, worker(world())],
}
async function drawn(page: string, env: Json): Promise<Letter[]> {
  host?.dispose()
  const [name, params, w] = PAGES[page]()
  host = await app(w, { env })
  await host.mount(name, params as never)
  await host.tick(600)
  return letters()
}

const sources = (dir: string): string[] =>
  readdirSync(dir).flatMap((f) => {
    const at = join(dir, f)
    return statSync(at).isDirectory() ? sources(at) : [at]
  })
it('is written in one file only', () => {
  const src = join(import.meta.dirname, '../src')
  expect(
    sources(src)
      .filter((f) => DRAWS.test(readFileSync(f, 'utf8')))
      .map((f) => f.slice(src.length + 1)),
  ).toEqual(['ui/ink.tsx'])
})

describe.each(Object.keys(PAGES))('on the page of %s', (page) => {
  it.each(['ios', 'ipados', 'android'])('a letter is as tall on %s as on a computer', async (platform) => {
    const env = platform === 'ipados' ? DESK : PHONE
    const usual = await drawn(page, { ...env, platform: 'macos' })
    const here = await drawn(page, { ...env, platform })
    expect(usual.length).toBeGreaterThan(0)
    expect(here).toHaveLength(usual.length)
    here.forEach((l, i) => {
      const than = usual[i]
      const big = (than.size ?? 0) >= 32
      // There a big one is cut at its line, 1.1 of its size; a phone draws all of it, 1.32.
      expect(l.size === undefined ? undefined : l.size * (big ? 1.32 : 1.1)).toEqual(
        than.size === undefined ? undefined : expect.closeTo(than.size * 1.1, 5),
      )
      // Android makes the line of one that stands alone as tall as it is; an iPhone draws over it.
      const [over, line] = platform === 'android' ? [0, 1.32] : [Math.round(0.183 * (l.size as number)), 1.1]
      expect([than.over, l.over]).toEqual([0, big ? over : 0])
      if (big) {
        // One line of it: with two, the next covers the dot of the first.
        expect(l.text).not.toContain('\n')
        // What is drawn and what is left over it stay inside its row.
        if (l.row) expect(l.over + line * (l.size as number)).toBeLessThanOrEqual(l.row)
      }
    })
  })

  it('no letter is read as a letter', async () => {
    for (const env of [PHONE, TURNED, DESK])
      for (const l of await drawn(page, env)) expect(l.words, JSON.stringify(l)).toMatch(/[a-z]{2}/)
  })
})
