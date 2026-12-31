/**
 * Each dashboard is composed twice, for a phone and for a computer: never the one stretched into the other. Its
 * source goes through the playground's compiler and the real VM, at the width of a phone, a tablet and a computer.
 */
import { describe, expect, it } from 'vitest'
import { DASHBOARDS, exampleOf } from '@/lib/dashboards'
// @ts-expect-error: plain JavaScript
import { compileApp } from '../lab/compile.mjs'
// @ts-expect-error: plain JavaScript
import { buildRuntime, NS } from '../scripts/build-lab.mjs'

const catalog = (await import('@iii-dev/native-ui/catalog.json')).default
const { createTestHost } = await import('@iii-dev/native-ui/testing')
const { runtime, names } = await buildRuntime()

interface Node {
  type: string
  props?: Record<string, unknown>
  slots?: Record<string, Node[]>
}
const all = (node: Node): Node[] => [node, ...Object.values(node.slots ?? {}).flatMap((kids) => kids.flatMap(all))]

/** Every node of a dashboard in a window of a width, once its first second went by. */
async function nodesOf(bundle: string, width: number): Promise<Node[]> {
  const windowClass = width < 720 ? 'compact' : 'wide'
  const host = await createTestHost({
    bundle,
    ns: NS,
    env: { width, height: 720, windowClass },
    stepBudgetMs: 2000,
    loadBudgetMs: 4000,
  })
  try {
    const inst = await host.mount('root', {})
    await host.settle()
    await host.tick(1000)
    expect(host.exceptions).toEqual([])
    expect(host.violations).toEqual([])
    return all(host.tree(inst) as unknown as Node)
  } finally {
    host.dispose()
  }
}

describe('dashboards', () => {
  it.each(DASHBOARDS.map((d) => [d.id, d] as const))('%s has a computer’s layout of its own', async (_, d) => {
    const { bundle } = compileApp(exampleOf(d)?.source ?? '', { catalog, runtime, sdkNames: names })
    const [phone, tablet, computer] = [
      await nodesOf(bundle, 390),
      await nodesOf(bundle, 780),
      await nodesOf(bundle, 1180),
    ]
    const kinds = (nodes: Node[]) => nodes.map((n) => n.type).join(' ')
    expect(tablet.length).toBeGreaterThan(10)
    expect(kinds(computer)).not.toBe(kinds(phone))
    // Tiles are the phone's cards put side by side: a computer's window is laid out by hand, and filled.
    expect(computer.map((n) => n.type)).not.toContain('Tiles')
    const fills = computer.some(
      (n) => (n.props?.height as number) >= 620 || (n.type === 'Row' && n.props?.weight === 1),
    )
    expect(fills).toBe(true)
  })
})
