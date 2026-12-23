/**
 * The SDK's conformance flows (packages/native-ui/conformance/*.json), replayed into the web host's tree:
 * every VM → host message applied in order, the person's TextField edits (the host → VM `text` entries)
 * counted as the host counts them, unmounts dropping their page; then the tree of every page instance
 * must read as the flow's `tree`, with the writes the flow says a host drops dropped.
 */

import { readdirSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { describe, expect, it } from 'vitest'
import type { Json } from '../src/host/catalog'
import { HostTree, type NodeView } from '../src/host/tree'

const require = createRequire(import.meta.url)
const dir = join(dirname(require.resolve('@iii-dev/native-ui/catalog.json')), 'conformance')

interface Flow {
  name: string
  order?: ('fromVm' | 'toVm')[]
  fromVm?: string[]
  toVm?: string[]
  tree?: Record<string, unknown>
  host?: { droppedWrites?: { node: number; text: string; count: number; hostCount: number; hostText: string }[] }
}

const flows = readdirSync(dir)
  .filter((f) => f.endsWith('.json'))
  .map((f) => JSON.parse(readFileSync(join(dir, f), 'utf8')) as Flow)
  .filter((f) => f.order && f.tree)

describe('conformance flows replay into the host tree', () => {
  it('has flows to replay', () => {
    expect(flows.length).toBeGreaterThan(10)
  })

  for (const flow of flows) {
    it(flow.name, () => {
      const tree = new HostTree()
      const steps = (flow.order ?? []).map((dir, i, all) => {
        const n = all.slice(0, i).filter((d) => d === dir).length
        return { dir, entries: JSON.parse((dir === 'fromVm' ? flow.fromVm : flow.toVm)?.[n] ?? '[]') as Json[][] }
      })
      // The person's edit, as the host counts it: keystrokes go out coalesced, so the count can jump.
      const type = (e: Json[]) => {
        const [, id, count, text] = e as [number, number, number, string]
        let got = 0
        do got = tree.edit(id, text)
        while (got < count)
        expect(got).toBe(count)
      }
      const done = new Set<Json[]>()
      for (const [i, step] of steps.entries()) {
        if (step.dir === 'fromVm') {
          // A write that crossed the person's next edit in flight: that edit was the host's first.
          const next = steps[i + 1]
          if (next?.dir === 'toVm') {
            for (const e of next.entries) {
              const crossed =
                e[0] === 4 &&
                step.entries.some(
                  (w) => w[0] === 2 && w[1] === e[1] && Array.isArray(w[3]) && (w[3][1] as number) < (e[2] as number),
                )
              if (crossed) {
                type(e)
                done.add(e)
              }
            }
          }
          for (const e of step.entries) if (typeof e[0] === 'number' && e[0] >= 1 && e[0] <= 8) tree.apply(e)
          tree.endOfMessage()
          continue
        }
        for (const e of step.entries) {
          if (done.has(e)) continue
          if (e[0] === 4) type(e)
          else if (e[0] === 7) tree.dropRoot(e[1] as number)
        }
      }
      expect(tree.violations).toEqual([])
      for (const [inst, expected] of Object.entries(flow.tree ?? {})) {
        const root = tree.roots.get(Number(inst))
        expect(root, `page ${inst} has a root`).toBeDefined()
        expect(tree.view(root as number)).toEqual(expected)
      }
      if (flow.host?.droppedWrites) expect(tree.droppedWrites).toEqual(flow.host.droppedWrites)
    })
  }
})

describe('a tree in named form loads back (a still)', () => {
  for (const flow of flows) {
    it(flow.name, () => {
      for (const expected of Object.values(flow.tree ?? {})) {
        const tree = new HostTree()
        const root = tree.load(expected as NodeView)
        expect(tree.violations).toEqual([])
        expect(root).not.toBeNull()
        expect(tree.view(root as number)).toEqual(expected)
      }
    })
  }

  it('reports what the catalogue refuses, as from the wire', () => {
    const tree = new HostTree()
    expect(tree.load({ type: 'Nope', id: 1 })).toBeNull()
    expect(tree.load({ type: 'Text', id: 2, props: { text: 'hi', shade: 3 } })).toBe(2)
    expect(tree.load({ type: 'Column', id: 3, slots: { lanes: [{ type: 'Text', id: 4 }] } })).toBe(3)
    expect(tree.violations).toEqual([
      'load: unknown type Nope',
      'load: Text has no prop shade',
      'load: Column has no slot lanes',
    ])
  })
})
