// WorkersPanel (canvas Ov1): a card per machine group, with its state and a chip per worker.
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { WorkersPanel } from '../EnvSide'

const w = (group: string, worker: string, more = {}) => ({
  group,
  worker,
  ready: true,
  restarts: 0,
  crashloop: false,
  ...more,
})
const machines = {
  groups: [
    {
      name: 'api',
      workers: [],
      current_workers: null,
      effective_size: null,
      size: '1x',
      replicas: { min: 1, max: 1, current: 1 },
    },
  ],
}

describe('WorkersPanel', () => {
  it('a card per group, with its machines; workers of the same name sit in each of their groups', () => {
    const html = renderToStaticMarkup(
      <WorkersPanel
        health={{ workers: [w('api', 'database'), w('jobs', 'database'), w('jobs', 'queue')] } as never}
        machines={machines}
        restartUrl="https://cloud.iii.dev/iii/registry/dev"
      />,
    )
    expect(html).toContain('aria-label="Group api"')
    expect(html).toContain('aria-label="Group jobs"')
    expect(html).toContain('3 of 3 up')
    expect(html).toContain('1 machine · 1x')
    expect(html.match(/>database</g)).toHaveLength(2)
    expect(html).toContain('Adjust size in iii cloud')
  })

  it('a worker down or restarting says so on its group, and the link is the way to restart it', () => {
    const html = renderToStaticMarkup(
      <WorkersPanel
        health={{ workers: [w('api', 'search', { ready: false }), w('jobs', 'queue', { restarts: 3 })] } as never}
        machines={null}
        restartUrl="https://cloud.iii.dev/iii/registry/dev"
      />,
    )
    expect(html).toContain('1 of 2 up')
    expect(html).toContain('1 not ready')
    expect(html).toContain('Restarting')
    expect(html).toContain('queue (3)')
    expect(html).toContain('Restart in iii cloud')
  })
})
