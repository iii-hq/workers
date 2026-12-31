import lab from '@/generated/lab.json'
import { BASE_PATH } from '@/lib/site'

/** What became of a source: a bundle that runs, or what stopped it. */
export interface Checked {
  ok: boolean
  stage: 'compile' | 'run' | 'lab'
  bundle?: string
  problems: string[]
  warnings: string[]
  /** What is on the screen, a node per line. */
  outline: string
  nodes: number
  bytes?: number
  compileMs?: number
  ms: number
}

/** How long a source may take before the worker is thought stuck: QuickJS has its own, shorter, limit. */
const STUCK_MS = 20_000

export interface Lab {
  check(source: string, theme: 'light' | 'dark'): Promise<Checked>
  dispose(): void
}

/** The compiler and the VM, in a worker of their own (lab/worker.mjs). It is started when first needed. */
export function createLab(): Lab {
  let worker: Worker | null = null
  let next = 1
  const waiting = new Map<number, { done: (c: Checked) => void; timer: number }>()

  const stop = (why: string) => {
    worker?.terminate()
    worker = null
    for (const { done, timer } of waiting.values()) {
      clearTimeout(timer)
      done({ ok: false, stage: 'lab', problems: [why], warnings: [], outline: '', nodes: 0, ms: 0 })
    }
    waiting.clear()
  }
  const start = () => {
    const w = new Worker(`${BASE_PATH}/lab/lab.js?v=${lab.sha256.slice(0, 12)}`)
    w.onmessage = ({ data }) => {
      const asked = waiting.get(data?.id)
      if (!asked) return
      clearTimeout(asked.timer)
      waiting.delete(data.id)
      asked.done(data)
    }
    w.onerror = (e) => {
      e.preventDefault()
      stop(e.message || 'the compiler did not load')
    }
    return w
  }
  return {
    check(source, theme) {
      worker ??= start()
      const id = next++
      return new Promise((done) => {
        const timer = window.setTimeout(() => stop('the app did not finish starting: it may loop forever'), STUCK_MS)
        waiting.set(id, { done, timer })
        worker?.postMessage({ id, source, theme })
      })
    },
    dispose: () => stop('the page closed'),
  }
}
