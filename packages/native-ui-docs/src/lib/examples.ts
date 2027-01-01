/**
 * The live examples: the manifest (examples/manifest.ts) with what the build wrote of each one
 * (src/generated/examples.json: its verbatim source, its catalogue, its bundle's hash).
 */

import { DEFAULT_HEIGHT, EXAMPLES, type ExampleMeta } from '../../examples/manifest'
import generated from '../generated/examples.json'
import { webDraws } from './catalog'
import { BASE_PATH } from './site'

export interface Example extends ExampleMeta {
  source: string
  catalog: number
  bytes: number | null
  /** The bundle's URL under the base path (with its hash, so a new build is fetched). */
  bundle: string
  height: number
  /** Whether the web preview draws it: nothing of a piece it lacks, and of catalogues 5 and 6 the sealed page and {@link DRAWN}. */
  live: boolean
}

interface Generated {
  source: string
  catalog: number
  bytes: number | null
  sha256: string | null
}

/** The examples of catalogues 5 and 6 that use only what the web preview draws (native-ui-web's README). */
const DRAWN = new Set(['button-hold', 'countdown', 'heat-grid', 'meter-select', 'scroll-snap', 'slider', 'timeline'])

const built = generated as unknown as Record<string, Generated>

export const examples: Example[] = EXAMPLES.map((meta) => {
  const g = built[meta.id]
  if (!g) throw new Error(`examples/${meta.id}.tsx is in the manifest but was not built`)
  return {
    ...meta,
    source: g.source,
    catalog: g.catalog,
    bytes: g.bytes,
    bundle: `${BASE_PATH}/bundles/${meta.id}.js${g.sha256 ? `?v=${g.sha256.slice(0, 12)}` : ''}`,
    height: meta.height ?? DEFAULT_HEIGHT,
    live:
      meta.component === 'HtmlView' ||
      DRAWN.has(meta.id) ||
      (g.catalog !== 5 && g.catalog !== 6 && webDraws(meta.component ?? '')),
  }
})

export function examplesOf(component: string): Example[] {
  return examples.filter((e) => e.component === component)
}

export function examplesFor(topic: 'composite' | 'api'): Example[] {
  return examples.filter((e) => e.topic === topic)
}

export function exampleById(id: string): Example | undefined {
  return examples.find((e) => e.id === id)
}
