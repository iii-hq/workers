import type { ExtensionIii } from '@iii-dev/console-ui'
import { z } from 'zod'
// tests/run_completed.rs observes the same on a real engine.
import sources from './sources.json'

let instance = 0

/** A source with its `{name}` filled in. */
function fill<T>(source: T, name: string, value: string): T {
  return JSON.parse(JSON.stringify(source).replaceAll(`{${name}}`, JSON.stringify(value).slice(1, -1)))
}

function register(dispose: Array<() => void>, subscribe: () => () => void) {
  try {
    dispose.push(subscribe())
  } catch {
    // One unavailable source shouldn't stop the others.
  }
}

function release(dispose: Array<() => void>) {
  for (const off of dispose.reverse()) {
    try {
      off()
    } catch {
      // Keep releasing the other observers and the handler.
    }
  }
}

const lifecycle = z.object({ observer_id: z.string(), state: z.string() })
const change = z.object({ run_id: z.string() })

export function observeChanges(iii: ExtensionIii, refresh: (runId?: string) => Promise<void>) {
  const id = `iii::workflow_page_${++instance}`
  const target = `${id}::${iii.browserId}`
  const dispose: Array<() => void> = []
  let live = false
  const onChange = async (event: unknown) => {
    const info = lifecycle.safeParse(event)
    if (info.success && info.data.observer_id === target) {
      const active = info.data.state === 'active'
      if (active === live) return
      live = active
      // A change between the initial read and activation may have been missed.
      return refresh()
    }
    const run = change.safeParse(event)
    if (!run.success) return refresh()
    live = true
    return refresh(run.data.run_id)
  }
  try {
    dispose.push(iii.on(id, onChange))
    // An observer of a missing function stays pending. Watch only our own.
    register(dispose, () => iii.observe(fill(sources.observer_state, 'target', target), target))
    register(dispose, () => iii.observe(sources.run_changed, target, { id: target }))
    for (const source of sources.approvals) register(dispose, () => iii.observe(source, target))
  } catch {
    // Focus, reconnect and the fallback read still work.
  }
  return {
    live: () => live,
    reconnect: () => {
      live = false
      return refresh()
    },
    stop: () => release(dispose),
  }
}

/** Only an unfolded row shows the turn's usage and whether it is parked. */
export function observeTurns(iii: ExtensionIii, runId: string, refresh: () => void) {
  const id = `iii::workflow_steps_${++instance}`
  const dispose: Array<() => void> = []
  try {
    dispose.push(iii.on(id, refresh))
    for (const source of fill(sources.turns, 'run_id', runId))
      register(dispose, () => iii.observe(source, `${id}::${iii.browserId}`))
  } catch {
    // The next change to the run also refreshes its steps.
  }
  return () => release(dispose)
}
