// WorkersPanel (canvas Ov1): a card per machine group, with its state and a chip per worker.
import { act } from 'react'
import { createRoot } from 'react-dom/client'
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

  it('a worker down or restarting says so on its group; read only, the panel has no restart', () => {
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
    expect(html).toContain('Adjust size in iii cloud')
    expect(html).not.toContain('aria-label="Restart')
    expect(html).not.toContain('Machines')
  })

  it('a group of dozens shows 12, those in trouble first, and Show more', async () => {
    const names = Array.from({ length: 20 }, (_, i) => `w${String(i).padStart(2, '0')}`)
    const workers = names.map((n) => w('app', n, n === 'w18' ? { restarts: 2 } : {}))
    const el = document.createElement('div')
    document.body.append(el)
    const root = createRoot(el)
    await act(async () => root.render(<WorkersPanel health={{ workers } as never} machines={null} />))
    const chips = () => [...el.querySelectorAll('.iii-cloud-wchip')].map((c) => c.textContent)
    expect(chips()).toEqual(['w18 (2)', ...names.slice(0, 11)])
    const more = el.querySelector<HTMLButtonElement>('button.iii-cloud-wmore')
    expect(more?.textContent).toBe('Show 8 more')
    await act(async () => more?.click())
    expect(chips()).toHaveLength(20)
    expect(more?.textContent).toBe('Show less')
    await act(async () => root.unmount())
    el.remove()
  })
})
