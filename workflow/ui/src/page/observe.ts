import type { ExtensionIii } from '@iii-dev/console-ui'
import { z } from 'zod'

let instance = 0
const runChanged = 'workflow::on-run-changed'
const node = { 'input.session_id': { $prefix: 'wf_' } }
const approval = { $or: [node, { 'input.session_metadata.parent_session_id': { $prefix: 'wf_' } }] }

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
    const state = { function_id: 'engine::on-observers-changed', filters: { 'input.observer_id': { $eq: target } } }
    register(dispose, () => iii.observe(state, target))
    register(dispose, () => iii.observe(runChanged, target, { id: target }))
    for (const function_id of ['approval::on-pending-created', 'approval::on-pending-resolved']) {
      const source = { function_id, filters: approval, capture: [] }
      register(dispose, () => iii.observe(source, target))
    }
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
  const filters = { 'input.session_id': { $prefix: `wf_${runId}_` } }
  const dispose: Array<() => void> = []
  try {
    dispose.push(iii.on(id, refresh))
    for (const function_id of ['harness::on-turn-started', 'harness::on-turn-completed']) {
      const source = { function_id, filters, capture: [] }
      register(dispose, () => iii.observe(source, `${id}::${iii.browserId}`))
    }
  } catch {
    // The next change to the run also refreshes its steps.
  }
  return () => release(dispose)
}
