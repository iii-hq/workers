import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { createHeldSpawnRenderer } from '.'

// The console supplies these through its import map; the package throws when
// it is loaded directly.
vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return { Badge: Plain, Button: Plain, Checkbox: Plain, Input: Plain }
})

const { tryRender } = createHeldSpawnRenderer({} as Host)

function spawn(fields: Partial<FunctionCallMessage>) {
  const message = { id: 'm1', role: 'function-call' as const, functionId: 'harness::spawn', input: {}, createdAt: 0 }
  // The call's id is the console's own field, beside the published ones.
  return tryRender(Object.assign(message, { functionCallId: 'c1' }, fields))
}

describe('createHeldSpawnRenderer', () => {
  // Prevents: an empty box in the place of a sub-agent that is being started.
  it('shows the task of a spawn that runs while no card is known', () => {
    const html = renderToStaticMarkup(spawn({ running: true, input: { task: 'Review the login form' } }))
    expect(html).toContain('Review the login form')
    expect(html).toContain('has not started yet')
  })

  it("leaves a spawn that is over, or still being written, to the console's own view", () => {
    expect(spawn({ running: false })).toBeNull()
    expect(spawn({ running: true, input: { _streaming: '{"ta' } })).toBeNull()
  })
})
