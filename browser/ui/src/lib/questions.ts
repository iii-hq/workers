import type { ExtensionIii } from '@iii-dev/console-ui'
import { z } from 'zod'

const option = z.object({
  i: z.number().int().nonnegative(),
  text: z.string(),
  group: z.string().optional(),
  disabled: z.boolean().optional(),
  selected: z.boolean().optional(),
})

// Only what the card shows. Moving the field (rect) must not reset an edit.
const ask = z.object({
  id: z.string(),
  site: z.string(),
  kind: z.enum(['alert', 'confirm', 'prompt', 'leave', 'list', 'date', 'color', 'file']),
  message: z.string().optional(),
  often: z.boolean().optional(),
  label: z.string().optional(),
  secret_value: z.string().optional(),
  multiple: z.boolean().optional(),
  options: z.array(option).optional(),
  type: z.enum(['date', 'time', 'datetime-local', 'month', 'week']).optional(),
  min: z.string().optional(),
  max: z.string().optional(),
  step: z.string().optional(),
  suggestions: z.array(z.string()).optional(),
  accept: z.array(z.string()).optional(),
  folder: z.boolean().optional(),
  capture: z.enum(['user', 'environment']).optional(),
})
const event = z.object({ session_id: z.string(), asks: z.array(ask) })

export type Ask = z.infer<typeof ask>
export type Answer = { ok: boolean; value?: string; picked?: number[]; again?: false } | { holding: true }
type Piece = { n: number; name: string; size: number; at: number; data: string }

export interface Question {
  key: string
  ask: Ask
  paused: boolean
  answer(answer: Answer): Promise<boolean>
  file(piece: Piece): Promise<boolean>
}

function same(a: Ask, b: Ask) {
  const { secret_value: first, ...left } = a
  const { secret_value: second, ...right } = b
  return first === second && JSON.stringify(left) === JSON.stringify(right)
}

/** One visible tab. The observer counts as a viewer even between reads. */
export function watchQuestions(
  iii: ExtensionIii,
  sessionId: string,
  handler: string,
  show: (question: Question | null) => void,
) {
  const tab = { session_id: sessionId, by: 'person' }
  let latest: Question | null = null
  let revision = 0
  let connected = true
  let stop: (() => void) | undefined

  function follow() {
    let active = true
    let ready = false
    let changed = 0
    let asks: Ask[] = []
    let retry: number | undefined
    const offs: Array<() => void> = []

    function display() {
      const next = asks.at(-1)
      if (!next) {
        latest = null
        show(null)
        return
      }
      const unchanged = latest && same(latest.ask, next)
      if (unchanged && !latest?.paused) return
      // The page can replace all the options without changing the id.
      if (!unchanged) revision++
      const target = { ...tab, ask_id: next.id }
      const question: Question = {
        key: JSON.stringify([sessionId, next.id, revision]),
        ask: next,
        paused: false,
        async answer(answer) {
          if (!current()) return false
          if ('picked' in answer) await read()
          return send('browser::ask::answer', { secret_answer: answer }, 'ok' in answer)
        },
        file: (piece) => send('browser::ask::file', { secret_file: piece }, false),
      }
      const current = () => active && ready && question === latest
      async function send(fn: string, payload: Record<string, unknown>, final: boolean) {
        if (!current()) return false
        const result = await iii.call<{ ok: boolean; held?: boolean }>(fn, { ...target, ...payload })
        if (!current()) return false
        if (result?.held || typeof result?.ok !== 'boolean') throw new Error()
        if (final || !result.ok) {
          changed++
          asks = asks.filter((item) => item.id !== target.ask_id)
          display()
        }
        return result.ok
      }
      latest = question
      show(question)
    }

    function receive(payload: unknown) {
      const parsed = event.safeParse(payload)
      if (!parsed.success || parsed.data.session_id !== sessionId) return false
      changed++
      asks = parsed.data.asks
      if (ready) display()
      return true
    }

    async function read() {
      const before = changed
      const result = await iii.call('browser::ask::get', tab)
      // An event while the read was on its way has the whole newer list.
      if (!active || before !== changed) return
      if (!receive(result)) throw new Error()
    }

    let observing = false
    try {
      offs.push(
        iii.on(handler, (payload) => {
          if (active) receive(payload)
        }),
      )
      offs.push(
        iii.observe(
          { function_id: 'browser::on-ask-event', args: { session_id: sessionId } },
          `${handler}::${iii.browserId}`,
          { max_in_flight: 1 },
        ),
      )
      observing = true
    } catch {
      // Without observers a read also counts as watching, for one minute.
    }
    async function refresh() {
      try {
        await read()
        if (!active) return
        ready = true
        display()
      } catch {
        // A failed read must never resume a file after a disconnect.
      }
      if (active && (!observing || !ready)) retry = window.setTimeout(refresh, 3000)
    }
    void refresh()
    return () => {
      active = false
      window.clearTimeout(retry)
      for (const off of offs.reverse()) off()
    }
  }

  function sync() {
    if (connected && !document.hidden) {
      stop ??= follow()
    } else if (stop) {
      stop()
      stop = undefined
      if (latest) {
        latest = { ...latest, paused: true }
        show(latest)
      }
    }
  }
  const disconnect = iii.addConnectionStateListener((state) => {
    connected = state === 'connected'
    sync()
  })
  document.addEventListener('visibilitychange', sync)
  sync()
  return () => {
    document.removeEventListener('visibilitychange', sync)
    disconnect()
    stop?.()
  }
}
