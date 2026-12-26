// What the Work read keeps of the containers, on list-shaped rows (they carry `attributes`).
import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { fetchWork } from './api'
import { outsideParts } from './model-outside'
import type { ActivitySummary } from './types'

const container = (name: string, o: Partial<ActivitySummary> = {}, attributes: Record<string, unknown> = {}): ActivitySummary =>
  ({ id: name, kind: 'container', label: 'Container', name, provider: 'containers', project_id: null, observed_state: 'running', reason: null, capabilities: ['stop', 'restart'], cpu_percent: 0, rss_bytes: 1, ports: null, attributes: { name, image: 'nginx', state: 'running', compose_project: null, ...attributes }, ...o }) as ActivitySummary

const running = [container('loja-a-web-1', {}, { compose_project: 'loja-a' }), container('vitrine-a'), container('loja-a-cache-1', {}, { compose_project: 'loja-a' })]
const stopped = container('demo-greenmail', { observed_state: 'stopped', reason: 'stopped', capabilities: ['restart'] }, { state: 'exited' })
const gone = container('gm-test-8748', { observed_state: 'stopped', reason: 'removed', capabilities: [] }, { state: 'exited' })

const iii = {
  call: async (fn: string, input: { filter?: { state?: string; provider?: string } }) => {
    if (fn === 'control-plane::status') return { state: 'ok' }
    if (fn !== 'control-plane::activities::list') return null
    const rows = input.filter?.provider === 'containers' ? [...running, stopped, gone] : input.filter?.state === 'active' ? running : []
    return { activities: rows, status: 'ok' }
  },
} as unknown as ExtensionIii

describe('the containers of the Work read', () => {
  it('drops the one that left Docker and keeps the stopped one that can restart', async () => {
    const snap = await fetchWork(iii)
    expect(snap.active.map((a) => a.id)).toEqual(['loja-a-web-1', 'vitrine-a', 'loja-a-cache-1', 'demo-greenmail'])
  })
  it('groups the containers of one Docker compose project', async () => {
    const parts = outsideParts((await fetchWork(iii)).active)
    expect(parts.containers.map((g) => [g.project, g.rows.map((r) => r.id)])).toEqual([
      ['loja-a', ['loja-a-web-1', 'loja-a-cache-1']],
      [null, ['vitrine-a', 'demo-greenmail']],
    ])
  })
})
