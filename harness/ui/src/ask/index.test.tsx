import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { createHeldSpawnRenderer } from '.'

const { tryRender } = createHeldSpawnRenderer({} as Host)
const spawn = (fields: object) =>
  tryRender({ functionId: 'harness::spawn', functionCallId: 'c1', input: {}, ...fields } as FunctionCallMessage)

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
