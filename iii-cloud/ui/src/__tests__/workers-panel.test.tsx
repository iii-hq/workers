// WorkersPanel: workers of the same name in several groups sit under their group's name.
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { WorkersPanel } from '../EnvSide'

vi.mock('@iii-dev/console-ui', async () => await import('./console-ui-mock'))
vi.mock('@iii-dev/console-ui/hooks', async () => await import('./hooks-mock'))

const w = (group: string, worker: string) => ({ group, worker, ready: true, restarts: 0, crashloop: false })

describe('WorkersPanel', () => {
  it('names the group over its tiles when there are several, and not when there is one', () => {
    const many = renderToStaticMarkup(
      <WorkersPanel
        health={{ workers: [w('api', 'database'), w('jobs', 'database'), w('jobs', 'queue')] } as never}
        machines={null}
      />,
    )
    expect(many).toContain('Group api')
    expect(many).toContain('Group jobs')
    const one = renderToStaticMarkup(
      <WorkersPanel health={{ workers: [w('api', 'database')] } as never} machines={null} />,
    )
    expect(one).not.toContain('Group api')
  })
})
