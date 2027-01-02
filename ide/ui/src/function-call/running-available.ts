import type { Host } from '@iii-dev/console-ui'

export const runningId = 'iii::background::running'
type Listener = (available: boolean) => void
const pages = new WeakMap<Host['iii'], ReturnType<typeof watch>>()
let sequence = 0

function watch(iii: Host['iii']) {
  const listeners = new Set<Listener>()
  let available = false
  let checking = false
  let again = false
  const check = async () => {
    if (checking) {
      again = true
      return
    }
    checking = true
    do {
      again = false
      let found = false
      try {
        const result = await iii.call<{ functions: { function_id: string }[] }>('engine::functions::list', {
          prefix: runningId,
          include_internal: true,
        })
        found = result.functions.some((row) => row.function_id === runningId)
      } catch {
        // An unavailable catalogue leaves the ordinary running row alone.
      }
      if (!again && available !== found) {
        available = found
        for (const listener of listeners) listener(found)
      }
    } while (again && listeners.size)
    checking = false
  }
  const id = `iii::shell-ui::running-functions::${++sequence}`
  const off: (() => void)[] = []
  try {
    off.push(iii.on(id, () => void check()))
    off.push(iii.observe({ function_id: 'engine::on-functions-changed' }, `${id}::${iii.browserId}`))
    off.push(iii.addConnectionStateListener((state) => {
      if (state === 'connected') void check()
    }))
  } catch {
    // A disconnected host may not accept observers yet.
  }
  void check()
  return (listener: Listener) => {
    listeners.add(listener)
    if (available) listener(true)
    return () => {
      listeners.delete(listener)
      if (listeners.size) return
      pages.delete(iii)
      for (const dispose of off.reverse()) dispose()
    }
  }
}

export function onRunningAvailable({ iii }: Host, listener: Listener) {
  const subscribe = pages.get(iii) ?? watch(iii)
  pages.set(iii, subscribe)
  return subscribe(listener)
}
